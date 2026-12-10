//! Cross-crate integration tests wiring `CELL-TEL` (`fmine-telemetry`, Layer S1) to `FMT-COL-1`
//! (`fmine-array`, Layer S0) via durable `TELS` binary framing and zero-allocation time-weighted
//! columnar compositing (`BD-242`, `BD-310`, plan §26.8 & §29.4).

use fmine_array::ArrayError;
use fmine_array::col::{ColumnarIntervalChunk, HoleComposite};
use fmine_telemetry::backpressure::{BoundedIngestEdge, IngestPolicy, audit_continuity};
use fmine_telemetry::segment::{
    DEFAULT_MAX_SEGMENT_BYTES, QUALITY_BAD_MASK, TelemetrySample, TelemetrySegment,
};

#[test]
fn test_cell_tel_ingest_tels_roundtrip_and_fmt_col_1_time_weighted_rollup() {
    let ingest_policy = IngestPolicy {
        site_id: "syn_mill_sag1".to_string(),
        seal_interval_ns: 1_000_000_000,
        max_segment_samples: 1_000,
        max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
        max_batch_admit_samples: 64,
        downsample_stride: 2,
        ring_capacity_samples: 64,
    };
    let mut edge = BoundedIngestEdge::new(ingest_policy).unwrap();

    // Feed 5 samples of signal 101 (mill feed t/h, scale 10^-1) and 2 samples of signal 202.
    // Signal 101 has intervals [0..100ms) @ 100.0, [100..300ms) @ 200.0, [300..400ms) @ 999.9 (BAD),
    // [400..401ms) @ 300.0.
    let batch = vec![
        TelemetrySample {
            signal_id: 101,
            timestamp_ns: 10_000_000_000,
            value_scaled: 1_000, // 100.0
            scale_exp10: -1,
            quality_flags: 0,
        },
        TelemetrySample {
            signal_id: 101,
            timestamp_ns: 10_100_000_000,
            value_scaled: 2_000, // 200.0
            scale_exp10: -1,
            quality_flags: 0,
        },
        TelemetrySample {
            signal_id: 101,
            timestamp_ns: 10_300_000_000,
            value_scaled: 9_999, // masked bad reading -> cleared validity bit
            scale_exp10: -1,
            quality_flags: QUALITY_BAD_MASK,
        },
        TelemetrySample {
            signal_id: 101,
            timestamp_ns: 10_400_000_000,
            value_scaled: 3_000, // 300.0
            scale_exp10: -1,
            quality_flags: 0x0002, // flagged but valid
        },
        TelemetrySample {
            signal_id: 202,
            timestamp_ns: 10_050_000_000,
            value_scaled: 50,
            scale_exp10: 0,
            quality_flags: 0,
        },
        TelemetrySample {
            signal_id: 202,
            timestamp_ns: 10_250_000_000,
            value_scaled: 75,
            scale_exp10: 0,
            quality_flags: 0,
        },
    ];
    let outcome = edge.ingest_batch(&batch).unwrap();
    assert_eq!(outcome.admitted_count, 6);
    assert_eq!(outcome.dropped_count, 0);
    let mut segments = outcome.sealed_segments;
    let receipts: Vec<_> = outcome.continuity_receipt.into_iter().collect();
    let flushed = edge.flush().unwrap().unwrap();
    segments.push(flushed.clone());
    let audit = audit_continuity(&segments, &receipts, edge.total_offered()).unwrap();
    assert_eq!(audit.total_sealed_samples, 6);
    assert_eq!(audit.total_receipt_dropped, 0);
    assert_eq!(audit.total_accounted, 6);

    // 1. Durable TELS binary serialization round-trip preserves exact SHA-256 segment_root.
    let tels_bytes = flushed.to_bytes().unwrap();
    let decoded = TelemetrySegment::from_bytes(&tels_bytes).unwrap();
    assert_eq!(decoded, flushed);
    assert_eq!(decoded.to_bytes().unwrap(), tels_bytes);

    // 2. Full multi-signal FMT-COL-1 chunk preserves both signals, round-trips byte-for-byte,
    //    prunes time spans via ChunkZoneMap, and refuses mixed-signal point compositing (bd-yfjq).
    let multi_chunk = decoded.to_columnar_chunk().unwrap();
    assert_eq!(multi_chunk.len(), 6);
    assert_eq!(
        multi_chunk.hole_dict(),
        &["sig:0000000101", "sig:0000000202"]
    );
    assert!(multi_chunk.zone_map().overlaps_depth_mm(100, 200));
    assert!(!multi_chunk.zone_map().overlaps_depth_mm(500, 600));
    let multi_bytes = multi_chunk.to_bytes();
    assert_eq!(
        ColumnarIntervalChunk::from_bytes(&multi_bytes).unwrap(),
        multi_chunk
    );
    let mut mixed_out = [HoleComposite::default(); 8];
    assert!(matches!(
        multi_chunk.composite_chunk_into(500, &mut mixed_out),
        Err(ArrayError::CompositeMeasurandMismatch { .. })
    ));

    // 3. Homogeneous single-signal FMT-COL-1 chunk composites with zero heap allocations and
    //    exact time-weighted conservation (skipping QUALITY_BAD_MASK without dropping it).
    let sig101_chunk = decoded.signal_to_columnar_chunk(101).unwrap();
    assert_eq!(sig101_chunk.len(), 4);
    assert!(!sig101_chunk.is_valid(2));
    let mut out = [HoleComposite::default(); 4];
    let n = sig101_chunk.composite_chunk_into(500, &mut out).unwrap();
    assert_eq!(n, 1);
    // Valid durations: 100ms @ 100.0 + 200ms @ 200.0 + 1ms @ 300.0 = 301ms total = 0.301 s
    // Weighted mean = (100*100 + 200*200 + 1*300) / 301 = 50300 / 301
    let expected_mean = 50_300.0 / 301.0;
    assert!((out[0].length_m - 0.301).abs() < 1e-12);
    assert!((out[0].mass_weighted_value - expected_mean).abs() < 1e-11);
}
