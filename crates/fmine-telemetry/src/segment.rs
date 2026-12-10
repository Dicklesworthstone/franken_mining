//! Determinism: BitwisePortable
//! Columnar telemetry segment batching, 250 ms timer / capacity sealing, SHA-256 segment roots,
//! and `(segment_root, offset_range)` trace references (`BD-242`, plan §26.8).

use std::collections::BTreeMap;

use fmine_array::col::{ColumnarIntervalChunk, IntervalRow, QualifierBits};
use fmine_core::Digest32;
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::det;
use fmine_core::hash::sha256;

use crate::TelemetryError;

/// Canonical `FMNE` frame tag for durable sealed telemetry segments (`CELL-TEL`, plan §26.8).
pub const TAG_TELEMETRY_SEGMENT: [u8; 4] = *b"TELS";

/// Current wire schema version for `FMNE` + `TELS` telemetry segment frames.
pub const FMT_TEL_V1: u16 = 1;

/// Maximum `site_id` byte length accepted in a `TELS` frame.
pub const MAX_SITE_ID_BYTES: usize = 256;

/// Maximum distinct `signal_id` columns admitted in one `TELS` frame.
pub const MAX_SEGMENT_COLUMNS: usize = 65_536;

/// Maximum total samples admitted in one `TELS` frame.
pub const MAX_SEGMENT_SAMPLES: usize = 4_000_000;

/// Quality-flag high bit (`0x8000`) marking an invalid/bad sensor sample that maps to a cleared
/// validity bitmap bit in `FMT-COL-1` (preserved in storage, skipped by compositing rollups).
pub const QUALITY_BAD_MASK: u16 = 0x8000;

/// Default telemetry segment seal timer: 250 ms in nanoseconds (plan §26.8).
pub const DEFAULT_SEAL_INTERVAL_NS: u64 = 250_000_000;

/// Default maximum segment payload size: 64 MiB (plan §26.7 budget table).
pub const DEFAULT_MAX_SEGMENT_BYTES: usize = 64 * 1024 * 1024;

/// Maximum permitted absolute base-10 exponent for fixed-point telemetry values.
pub const MAX_ABS_SCALE_EXP10: i8 = 12;

/// Canonical domain prefix for telemetry segment root hashing.
const SEGMENT_DOMAIN_PREFIX: &[u8] = b"fmine:telemetry-segment:v1\0";

/// Estimated encoded bytes per sample inside a columnar segment (8B ts + 8B val + 2B quality).
pub const ESTIMATED_BYTES_PER_SAMPLE: usize = 18;

/// Why a telemetry segment was sealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum SealReason {
    /// Timer elapsed (`timestamp_ns - first_ts_ns >= seal_interval_ns`, default 250 ms).
    Timer250Ms = 1,
    /// Segment sample count or byte budget reached.
    CapacityReached = 2,
    /// Early seal triggered by ingest overload backpressure (plan §26.8).
    EarlyBackpressureSeal = 3,
    /// Explicit caller flush (e.g. clean shutdown or end of shift window).
    ExplicitFlush = 4,
}

impl SealReason {
    #[must_use]
    pub const fn tag_byte(self) -> u8 {
        self as u8
    }

    /// Decode a canonical wire tag byte into [`SealReason`].
    pub fn from_tag_byte(tag: u8) -> Result<Self, TelemetryError> {
        match tag {
            1 => Ok(Self::Timer250Ms),
            2 => Ok(Self::CapacityReached),
            3 => Ok(Self::EarlyBackpressureSeal),
            4 => Ok(Self::ExplicitFlush),
            other => Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!("unknown SealReason tag byte {other}"),
            }),
        }
    }
}

/// One raw telemetry measurement in bit-portable fixed-point representation:
/// physical value = `value_scaled * 10^scale_exp10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetrySample {
    pub signal_id: u32,
    pub timestamp_ns: u64,
    pub value_scaled: i64,
    pub scale_exp10: i8,
    pub quality_flags: u16,
}

impl TelemetrySample {
    /// Validate fixed-point scale bounds.
    pub fn validate(&self) -> Result<(), TelemetryError> {
        if !(-MAX_ABS_SCALE_EXP10..=MAX_ABS_SCALE_EXP10).contains(&self.scale_exp10) {
            return Err(TelemetryError::InvalidConfig {
                field: "scale_exp10",
                detail: format!(
                    "scale_exp10 {} outside [-{}, {}]",
                    self.scale_exp10, MAX_ABS_SCALE_EXP10, MAX_ABS_SCALE_EXP10
                ),
            });
        }
        Ok(())
    }
}

/// Columnar storage for a single `signal_id` within a sealed segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalColumn {
    pub signal_id: u32,
    pub scale_exp10: i8,
    pub timestamps_ns: Vec<u64>,
    pub values_scaled: Vec<i64>,
    pub quality_flags: Vec<u16>,
}

impl SignalColumn {
    /// Number of samples in this column.
    #[must_use]
    pub fn len(&self) -> usize {
        self.timestamps_ns.len()
    }

    /// Returns `true` if the column has zero samples.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.timestamps_ns.is_empty()
    }

    /// Reconstruct sample at index `idx`.
    #[must_use]
    pub fn sample_at(&self, idx: usize) -> Option<TelemetrySample> {
        Some(TelemetrySample {
            signal_id: self.signal_id,
            timestamp_ns: *self.timestamps_ns.get(idx)?,
            value_scaled: *self.values_scaled.get(idx)?,
            scale_exp10: self.scale_exp10,
            quality_flags: *self.quality_flags.get(idx)?,
        })
    }
}

/// Immutable sealed columnar telemetry segment with SHA-256 content root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySegment {
    pub site_id: String,
    pub segment_seq: u64,
    pub seal_reason: SealReason,
    pub first_ts_ns: u64,
    pub last_ts_ns: u64,
    pub sample_count: u64,
    pub estimated_bytes: usize,
    pub columns: BTreeMap<u32, SignalColumn>,
    pub segment_root: Digest32,
}

impl TelemetrySegment {
    /// Compute canonical bytes and SHA-256 root digest over header metadata and columnar payload.
    pub fn compute_root(&self) -> Result<Digest32, TelemetryError> {
        let mut buf = Vec::new();
        buf.extend_from_slice(SEGMENT_DOMAIN_PREFIX);
        let site_len = u32::try_from(self.site_id.len()).map_err(|_| TelemetryError::Overflow)?;
        buf.extend_from_slice(&site_len.to_le_bytes());
        buf.extend_from_slice(self.site_id.as_bytes());
        buf.extend_from_slice(&self.segment_seq.to_le_bytes());
        buf.push(self.seal_reason.tag_byte());
        buf.extend_from_slice(&self.first_ts_ns.to_le_bytes());
        buf.extend_from_slice(&self.last_ts_ns.to_le_bytes());
        buf.extend_from_slice(&self.sample_count.to_le_bytes());

        let col_count = u32::try_from(self.columns.len()).map_err(|_| TelemetryError::Overflow)?;
        buf.extend_from_slice(&col_count.to_le_bytes());
        for (&sig_id, col) in &self.columns {
            if col.signal_id != sig_id
                || col.timestamps_ns.len() != col.values_scaled.len()
                || col.timestamps_ns.len() != col.quality_flags.len()
            {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "column {sig_id} internal vector lengths or signal_id mismatch"
                    ),
                });
            }
            buf.extend_from_slice(&sig_id.to_le_bytes());
            buf.push(col.scale_exp10 as u8);
            let n = u32::try_from(col.timestamps_ns.len()).map_err(|_| TelemetryError::Overflow)?;
            buf.extend_from_slice(&n.to_le_bytes());
            // Delta-encode monotonic timestamps and values into the canonical digest stream.
            let mut prev_ts = 0_u64;
            let mut prev_val = 0_i64;
            for i in 0..col.timestamps_ns.len() {
                let ts = col.timestamps_ns[i];
                let d_ts = if i == 0 {
                    ts
                } else {
                    ts.checked_sub(prev_ts)
                        .ok_or(TelemetryError::OutOfOrderTimestamp {
                            signal_id: sig_id,
                            prev_ts_ns: prev_ts,
                            got_ts_ns: ts,
                        })?
                };
                prev_ts = ts;
                let val = col.values_scaled[i];
                let d_val = if i == 0 {
                    i128::from(val)
                } else {
                    i128::from(val) - i128::from(prev_val)
                };
                prev_val = val;
                buf.extend_from_slice(&d_ts.to_le_bytes());
                buf.extend_from_slice(&d_val.to_le_bytes());
                buf.extend_from_slice(&col.quality_flags[i].to_le_bytes());
            }
        }
        Ok(sha256(&buf))
    }

    /// Verify structural invariants (`site_id`, `sample_count`, exact `first_ts_ns`/`last_ts_ns`
    /// column bounds, scale bounds) and that `self.segment_root` matches the canonical content
    /// digest (`FMINE-REF-505` on mismatch).
    pub fn verify_root(&self) -> Result<(), TelemetryError> {
        if self.site_id.trim().is_empty() {
            return Err(TelemetryError::InvalidConfig {
                field: "site_id",
                detail: "telemetry segment site_id must be non-empty".to_string(),
            });
        }
        let mut actual_count = 0_u64;
        let mut min_ts = u64::MAX;
        let mut max_ts = 0_u64;
        for (&sig_key, col) in &self.columns {
            if col.signal_id != sig_key {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "segment {} column map key {sig_key} != col.signal_id {}",
                        self.segment_seq, col.signal_id
                    ),
                });
            }
            if !(-MAX_ABS_SCALE_EXP10..=MAX_ABS_SCALE_EXP10).contains(&col.scale_exp10) {
                return Err(TelemetryError::InvalidConfig {
                    field: "scale_exp10",
                    detail: format!(
                        "column {} scale_exp10 {} outside [-{}, {}]",
                        col.signal_id, col.scale_exp10, MAX_ABS_SCALE_EXP10, MAX_ABS_SCALE_EXP10
                    ),
                });
            }
            if col.timestamps_ns.len() != col.values_scaled.len()
                || col.timestamps_ns.len() != col.quality_flags.len()
            {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "segment {} column {} length mismatch",
                        self.segment_seq, col.signal_id
                    ),
                });
            }
            let n = u64::try_from(col.len()).map_err(|_| TelemetryError::Overflow)?;
            actual_count = actual_count
                .checked_add(n)
                .ok_or(TelemetryError::Overflow)?;
            if let Some(&first_col_ts) = col.timestamps_ns.first() {
                min_ts = min_ts.min(first_col_ts);
            }
            if let Some(&last_col_ts) = col.timestamps_ns.last() {
                max_ts = max_ts.max(last_col_ts);
            }
        }
        if actual_count != self.sample_count {
            return Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "segment {} declared sample_count {} != actual column samples {}",
                    self.segment_seq, self.sample_count, actual_count
                ),
            });
        }
        if self.sample_count > 0 {
            if self.first_ts_ns > self.last_ts_ns {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "segment {} inverted bounds {} > {}",
                        self.segment_seq, self.first_ts_ns, self.last_ts_ns
                    ),
                });
            }
            if self.first_ts_ns != min_ts || self.last_ts_ns != max_ts {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "segment {} declared bounds [{}..{}] != actual column bounds [{}..{}]",
                        self.segment_seq, self.first_ts_ns, self.last_ts_ns, min_ts, max_ts
                    ),
                });
            }
        } else if self.first_ts_ns != 0 || self.last_ts_ns != 0 {
            return Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "empty segment {} must have zero timestamp bounds, got [{}..{}]",
                    self.segment_seq, self.first_ts_ns, self.last_ts_ns
                ),
            });
        }
        let computed = self.compute_root()?;
        if computed == self.segment_root {
            Ok(())
        } else {
            Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "segment {} root expected {}, computed {}",
                    self.segment_seq,
                    self.segment_root.to_hex(),
                    computed.to_hex()
                ),
            })
        }
    }

    /// Encode this verified segment into a canonical CRC32C-checked `FMNE` (`TELS` v1) frame.
    pub fn to_bytes(&self) -> Result<Vec<u8>, TelemetryError> {
        self.verify_root()?;
        if self.site_id.len() > MAX_SITE_ID_BYTES {
            return Err(TelemetryError::InvalidConfig {
                field: "site_id",
                detail: format!(
                    "site_id length {} exceeds MAX_SITE_ID_BYTES ({MAX_SITE_ID_BYTES})",
                    self.site_id.len()
                ),
            });
        }
        if self.columns.len() > MAX_SEGMENT_COLUMNS {
            return Err(TelemetryError::InvalidConfig {
                field: "columns",
                detail: format!(
                    "column count {} exceeds MAX_SEGMENT_COLUMNS ({MAX_SEGMENT_COLUMNS})",
                    self.columns.len()
                ),
            });
        }
        if self.sample_count > MAX_SEGMENT_SAMPLES as u64 {
            return Err(TelemetryError::InvalidConfig {
                field: "sample_count",
                detail: format!(
                    "sample_count {} exceeds MAX_SEGMENT_SAMPLES ({MAX_SEGMENT_SAMPLES})",
                    self.sample_count
                ),
            });
        }

        let mut enc = Encoder::new_frame(TAG_TELEMETRY_SEGMENT, FMT_TEL_V1);
        enc.try_put_str(&self.site_id)
            .map_err(|e| TelemetryError::InvalidConfig {
                field: "site_id",
                detail: e.to_string(),
            })?;
        enc.put_u64(self.segment_seq);
        enc.put_u8(self.seal_reason.tag_byte());
        enc.put_u64(self.first_ts_ns);
        enc.put_u64(self.last_ts_ns);
        enc.put_u64(self.sample_count);

        let col_count = u32::try_from(self.columns.len()).map_err(|_| TelemetryError::Overflow)?;
        enc.put_u32(col_count);
        for (&sig_id, col) in &self.columns {
            if col.is_empty() {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!("signal {sig_id} column is empty in canonical TELS frame"),
                });
            }
            enc.put_u32(sig_id);
            enc.put_u8(col.scale_exp10 as u8);
            let n = u32::try_from(col.len()).map_err(|_| TelemetryError::Overflow)?;
            enc.put_u32(n);
            let mut prev_ts = 0_u64;
            for i in 0..col.len() {
                let ts = col.timestamps_ns[i];
                let d_ts = if i == 0 {
                    ts
                } else {
                    ts.checked_sub(prev_ts)
                        .ok_or(TelemetryError::OutOfOrderTimestamp {
                            signal_id: sig_id,
                            prev_ts_ns: prev_ts,
                            got_ts_ns: ts,
                        })?
                };
                prev_ts = ts;
                enc.put_u64(d_ts);
                enc.put_i64(col.values_scaled[i]);
                enc.put_u16(col.quality_flags[i]);
            }
        }
        enc.put_fixed(&self.segment_root.0);
        Ok(enc.finish())
    }

    /// Decode and verify a canonical `FMNE` (`TELS` v1) telemetry segment frame.
    /// Enforces strictly ascending `signal_id` order, bounds collection pre-allocations against
    /// `Decoder::remaining()`, and verifies exact `segment_root` integrity (`FMINE-REF-505`).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TelemetryError> {
        let map_codec = |e: fmine_core::codec::CodecError| TelemetryError::DigestMismatch {
            kind: "telemetry_segment",
            detail: e.to_string(),
        };
        let mut dec = Decoder::open_frame(bytes, TAG_TELEMETRY_SEGMENT, FMT_TEL_V1, FMT_TEL_V1)
            .map_err(map_codec)?;
        let site_id = dec
            .get_str(MAX_SITE_ID_BYTES)
            .map_err(map_codec)?
            .to_string();
        let segment_seq = dec.get_u64().map_err(map_codec)?;
        let seal_reason = SealReason::from_tag_byte(dec.get_u8().map_err(map_codec)?)?;
        let first_ts_ns = dec.get_u64().map_err(map_codec)?;
        let last_ts_ns = dec.get_u64().map_err(map_codec)?;
        let sample_count = dec.get_u64().map_err(map_codec)?;
        if sample_count > MAX_SEGMENT_SAMPLES as u64 {
            return Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "sample_count {sample_count} exceeds MAX_SEGMENT_SAMPLES ({MAX_SEGMENT_SAMPLES})"
                ),
            });
        }
        let col_count = dec.get_u32().map_err(map_codec)? as usize;
        if col_count > MAX_SEGMENT_COLUMNS {
            return Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "column count {col_count} exceeds MAX_SEGMENT_COLUMNS ({MAX_SEGMENT_COLUMNS})"
                ),
            });
        }
        // Each column header is 9 bytes (4B signal_id + 1B scale + 4B len) plus 32B trailing root.
        let min_col_bytes = col_count.saturating_mul(9).saturating_add(32);
        if min_col_bytes > dec.remaining() {
            return Err(TelemetryError::DigestMismatch {
                kind: "telemetry_segment",
                detail: format!(
                    "column count {col_count} requires at least {min_col_bytes} bytes, {} remain",
                    dec.remaining()
                ),
            });
        }

        let mut columns = BTreeMap::new();
        let mut prev_sig_id: Option<u32> = None;
        let mut decoded_samples = 0_usize;
        for _ in 0..col_count {
            let sig_id = dec.get_u32().map_err(map_codec)?;
            if prev_sig_id.is_some_and(|prev| sig_id <= prev) {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "non-canonical signal_id order in TELS frame at signal {sig_id}"
                    ),
                });
            }
            prev_sig_id = Some(sig_id);

            let scale_exp10 = dec.get_u8().map_err(map_codec)? as i8;
            if !(-MAX_ABS_SCALE_EXP10..=MAX_ABS_SCALE_EXP10).contains(&scale_exp10) {
                return Err(TelemetryError::InvalidConfig {
                    field: "scale_exp10",
                    detail: format!(
                        "column {sig_id} scale_exp10 {scale_exp10} outside [-{MAX_ABS_SCALE_EXP10}, {MAX_ABS_SCALE_EXP10}]"
                    ),
                });
            }
            let n = dec.get_u32().map_err(map_codec)? as usize;
            if n == 0 {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!("signal {sig_id} column has zero samples in TELS frame"),
                });
            }
            let next_total = decoded_samples
                .checked_add(n)
                .ok_or(TelemetryError::Overflow)?;
            if next_total > MAX_SEGMENT_SAMPLES {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "total samples {next_total} exceeds MAX_SEGMENT_SAMPLES ({MAX_SEGMENT_SAMPLES})"
                    ),
                });
            }
            // Each sample occupies 18 bytes (8B d_ts + 8B val + 2B quality) plus 32B trailing root.
            let min_sample_bytes = n.saturating_mul(18).saturating_add(32);
            if min_sample_bytes > dec.remaining() {
                return Err(TelemetryError::DigestMismatch {
                    kind: "telemetry_segment",
                    detail: format!(
                        "signal {sig_id} sample count {n} requires {min_sample_bytes} bytes, {} remain",
                        dec.remaining()
                    ),
                });
            }
            decoded_samples = next_total;

            let mut timestamps_ns = Vec::with_capacity(n);
            let mut values_scaled = Vec::with_capacity(n);
            let mut quality_flags = Vec::with_capacity(n);
            let mut prev_ts = 0_u64;
            for i in 0..n {
                let d_ts = dec.get_u64().map_err(map_codec)?;
                let ts = if i == 0 {
                    d_ts
                } else {
                    prev_ts.checked_add(d_ts).ok_or(TelemetryError::Overflow)?
                };
                prev_ts = ts;
                let val = dec.get_i64().map_err(map_codec)?;
                let q = dec.get_u16().map_err(map_codec)?;
                timestamps_ns.push(ts);
                values_scaled.push(val);
                quality_flags.push(q);
            }
            columns.insert(
                sig_id,
                SignalColumn {
                    signal_id: sig_id,
                    scale_exp10,
                    timestamps_ns,
                    values_scaled,
                    quality_flags,
                },
            );
        }

        let segment_root = Digest32(dec.get_fixed::<32>().map_err(map_codec)?);
        dec.finish().map_err(map_codec)?;
        let estimated_bytes = decoded_samples.saturating_mul(ESTIMATED_BYTES_PER_SAMPLE);
        let segment = Self {
            site_id,
            segment_seq,
            seal_reason,
            first_ts_ns,
            last_ts_ns,
            sample_count,
            estimated_bytes,
            columns,
            segment_root,
        };
        segment.verify_root()?;
        Ok(segment)
    }

    /// Export this verified `CELL-TEL` segment into an S0 `FMT-COL-1` 64-byte-aligned columnar
    /// chunk (`fmine-array::col::ColumnarIntervalChunk`, `BD-310`, plan §29.4).
    ///
    /// Mapping:
    /// - Each `SignalColumn` maps to one canonical run `hole_id = "sig:{signal_id:010}"`.
    /// - Intervals `[from_mm, to_mm)` encode elapsed milliseconds from `self.first_ts_ns` (minimum
    ///   1 ms tick when consecutive timestamps are equal or on the trailing sample), so `FMT-COL-1`
    ///   `composite_chunk_into` produces exact time-weighted rollups in seconds (`1000 ms = 1 s`).
    /// - Fixed-point values convert deterministically via `fmine_core::det::powi(10.0, |scale|)`;
    ///   samples with [`QUALITY_BAD_MASK`] (`0x8000`) set clear their validity bitmap bit without
    ///   dropping the row; non-zero quality flags carry `QualifierBits::COMMITTED_FLAGGED`.
    pub fn to_columnar_chunk(&self) -> Result<ColumnarIntervalChunk, TelemetryError> {
        self.verify_root()?;
        let row_cap = usize::try_from(self.sample_count).map_err(|_| TelemetryError::Overflow)?;
        if row_cap > MAX_SEGMENT_SAMPLES {
            return Err(TelemetryError::InvalidConfig {
                field: "sample_count",
                detail: format!(
                    "sample_count {row_cap} exceeds MAX_SEGMENT_SAMPLES ({MAX_SEGMENT_SAMPLES})"
                ),
            });
        }
        let mut chunk = ColumnarIntervalChunk::with_capacity(row_cap, self.columns.len());
        for (&sig_id, col) in &self.columns {
            self.append_signal_column_to_chunk(&mut chunk, sig_id, col)?;
        }
        Ok(chunk)
    }

    /// Export a single `signal_id` column of this verified `CELL-TEL` segment into a homogeneous
    /// `FMT-COL-1` chunk suitable for zero-allocation time-weighted `composite_chunk_into` rollups.
    pub fn signal_to_columnar_chunk(
        &self,
        signal_id: u32,
    ) -> Result<ColumnarIntervalChunk, TelemetryError> {
        self.verify_root()?;
        let col = self
            .columns
            .get(&signal_id)
            .ok_or_else(|| TelemetryError::InvalidTraceRef {
                detail: format!("signal {signal_id} absent from segment"),
            })?;
        let mut chunk = ColumnarIntervalChunk::with_capacity(col.len(), 1);
        self.append_signal_column_to_chunk(&mut chunk, signal_id, col)?;
        Ok(chunk)
    }

    fn append_signal_column_to_chunk(
        &self,
        chunk: &mut ColumnarIntervalChunk,
        sig_id: u32,
        col: &SignalColumn,
    ) -> Result<(), TelemetryError> {
        let hole_id = format!("sig:{sig_id:010}");
        let measurand_id = (sig_id & 0x0fff) as u16;
        let pow10 = det::powi(10.0, i32::from(col.scale_exp10).abs());
        let mut prev_to_mm: Option<i32> = None;

        for i in 0..col.len() {
            let rel_ns = col.timestamps_ns[i]
                .checked_sub(self.first_ts_ns)
                .ok_or(TelemetryError::Overflow)?;
            let rel_ms_i32 =
                i32::try_from(rel_ns / 1_000_000).map_err(|_| TelemetryError::Overflow)?;
            let from_mm = match prev_to_mm {
                Some(prev) => prev.max(rel_ms_i32),
                None => rel_ms_i32,
            };
            let to_mm = if i + 1 < col.len() {
                let next_rel_ns = col.timestamps_ns[i + 1]
                    .checked_sub(self.first_ts_ns)
                    .ok_or(TelemetryError::Overflow)?;
                let next_ms_i32 =
                    i32::try_from(next_rel_ns / 1_000_000).map_err(|_| TelemetryError::Overflow)?;
                if next_ms_i32 > from_mm {
                    next_ms_i32
                } else {
                    from_mm.checked_add(1).ok_or(TelemetryError::Overflow)?
                }
            } else {
                from_mm.checked_add(1).ok_or(TelemetryError::Overflow)?
            };
            prev_to_mm = Some(to_mm);

            let raw_val = col.values_scaled[i] as f64;
            let value = if col.scale_exp10 >= 0 {
                raw_val * pow10
            } else {
                raw_val / pow10
            };
            if !value.is_finite() {
                return Err(TelemetryError::Overflow);
            }

            let qflags = col.quality_flags[i];
            let valid = (qflags & QUALITY_BAD_MASK) == 0;
            let qualifiers = if qflags == 0 {
                QualifierBits::NONE
            } else {
                QualifierBits::COMMITTED_FLAGGED
            };

            chunk
                .push(IntervalRow {
                    hole_id: &hole_id,
                    from_mm,
                    to_mm,
                    measurand_id,
                    qualifiers,
                    valid,
                    value,
                    dry_density_t_m3: 1.0,
                    error_variance: 0.0,
                    xyz: None,
                })
                .map_err(|e| TelemetryError::InvalidConfig {
                    field: "fmt_col_1",
                    detail: e.to_string(),
                })?;
        }
        Ok(())
    }
}

/// Reference stored inside a ledger transition fact pointing back to its raw high-rate trace
/// (`(segment_root, signal_id, start_offset..end_offset)`, plan §26.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentTraceRef {
    pub segment_root: Digest32,
    pub signal_id: u32,
    pub start_offset: u32,
    pub end_offset: u32,
}

/// Resolve a [`SegmentTraceRef`] against a sealed [`TelemetrySegment`], verifying segment integrity
/// and offset bounds before returning the exact raw trace slice.
pub fn slice_trace(
    segment: &TelemetrySegment,
    trace_ref: &SegmentTraceRef,
) -> Result<Vec<TelemetrySample>, TelemetryError> {
    segment.verify_root()?;
    if segment.segment_root != trace_ref.segment_root {
        return Err(TelemetryError::InvalidTraceRef {
            detail: format!(
                "segment_root mismatch: ref {}, segment {}",
                trace_ref.segment_root.to_hex(),
                segment.segment_root.to_hex()
            ),
        });
    }
    if trace_ref.start_offset >= trace_ref.end_offset {
        return Err(TelemetryError::InvalidTraceRef {
            detail: format!(
                "empty or inverted trace range {}..{}",
                trace_ref.start_offset, trace_ref.end_offset
            ),
        });
    }
    let col = segment.columns.get(&trace_ref.signal_id).ok_or_else(|| {
        TelemetryError::InvalidTraceRef {
            detail: format!("signal {} absent from segment", trace_ref.signal_id),
        }
    })?;
    let start = trace_ref.start_offset as usize;
    let end = trace_ref.end_offset as usize;
    if end > col.len() {
        return Err(TelemetryError::InvalidTraceRef {
            detail: format!(
                "trace range {}..{} out of bounds for signal {} len {}",
                start,
                end,
                trace_ref.signal_id,
                col.len()
            ),
        });
    }
    let mut out = Vec::with_capacity(end - start);
    for idx in start..end {
        if let Some(s) = col.sample_at(idx) {
            out.push(s);
        }
    }
    Ok(out)
}

/// Configuration for sealing columnar telemetry segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentPolicy {
    pub site_id: String,
    pub seal_interval_ns: u64,
    pub max_segment_samples: usize,
    pub max_segment_bytes: usize,
}

impl SegmentPolicy {
    /// Validate policy bounds (zero interval/capacity or empty site_id refused).
    pub fn validate(&self) -> Result<(), TelemetryError> {
        if self.site_id.trim().is_empty() {
            return Err(TelemetryError::InvalidConfig {
                field: "site_id",
                detail: "site_id must be non-empty".to_string(),
            });
        }
        if self.seal_interval_ns == 0 {
            return Err(TelemetryError::InvalidConfig {
                field: "seal_interval_ns",
                detail: "seal_interval_ns must be > 0".to_string(),
            });
        }
        if self.max_segment_samples == 0 {
            return Err(TelemetryError::InvalidConfig {
                field: "max_segment_samples",
                detail: "max_segment_samples must be > 0".to_string(),
            });
        }
        if self.max_segment_bytes < ESTIMATED_BYTES_PER_SAMPLE {
            return Err(TelemetryError::InvalidConfig {
                field: "max_segment_bytes",
                detail: format!(
                    "max_segment_bytes must be >= {ESTIMATED_BYTES_PER_SAMPLE}, got {}",
                    self.max_segment_bytes
                ),
            });
        }
        Ok(())
    }
}

/// Deterministic columnar telemetry segment builder implementing 250 ms timer and capacity sealing.
#[derive(Debug, Clone)]
pub struct SegmentLogBuilder {
    policy: SegmentPolicy,
    next_seq: u64,
    columns: BTreeMap<u32, SignalColumn>,
    /// Tracks last timestamp per signal across segment boundaries so monotonicity holds globally.
    last_ts_by_signal: BTreeMap<u32, u64>,
    /// Tracks declared fixed-point scale per signal across segment boundaries.
    scale_by_signal: BTreeMap<u32, i8>,
    first_ts_ns: Option<u64>,
    last_ts_ns: u64,
    open_samples: usize,
    open_bytes: usize,
}

impl SegmentLogBuilder {
    /// Construct a validated builder starting at `segment_seq = 0`.
    pub fn new(policy: SegmentPolicy) -> Result<Self, TelemetryError> {
        policy.validate()?;
        Ok(Self {
            policy,
            next_seq: 0,
            columns: BTreeMap::new(),
            last_ts_by_signal: BTreeMap::new(),
            scale_by_signal: BTreeMap::new(),
            first_ts_ns: None,
            last_ts_ns: 0,
            open_samples: 0,
            open_bytes: 0,
        })
    }

    /// Number of unsealed samples currently buffered.
    #[must_use]
    pub const fn open_sample_count(&self) -> usize {
        self.open_samples
    }

    /// Estimated unsealed payload size in bytes.
    #[must_use]
    pub const fn open_estimated_bytes(&self) -> usize {
        self.open_bytes
    }

    /// Pre-validate an entire incoming batch for fixed-point scale consistency and per-signal
    /// timestamp monotonicity without mutating builder state.
    pub fn validate_batch(&self, batch: &[TelemetrySample]) -> Result<(), TelemetryError> {
        let mut pending_scales: BTreeMap<u32, i8> = BTreeMap::new();
        let mut pending_ts: BTreeMap<u32, u64> = BTreeMap::new();
        for sample in batch {
            sample.validate()?;
            let expected_scale = pending_scales
                .get(&sample.signal_id)
                .copied()
                .or_else(|| self.scale_by_signal.get(&sample.signal_id).copied());
            if let Some(exp10) = expected_scale
                && exp10 != sample.scale_exp10
            {
                return Err(TelemetryError::ScaleMismatch {
                    signal_id: sample.signal_id,
                    expected_exp10: exp10,
                    got_exp10: sample.scale_exp10,
                });
            }
            pending_scales.insert(sample.signal_id, sample.scale_exp10);

            let prev_ts = pending_ts
                .get(&sample.signal_id)
                .copied()
                .or_else(|| self.last_ts_by_signal.get(&sample.signal_id).copied());
            if let Some(prev) = prev_ts
                && sample.timestamp_ns < prev
            {
                return Err(TelemetryError::OutOfOrderTimestamp {
                    signal_id: sample.signal_id,
                    prev_ts_ns: prev,
                    got_ts_ns: sample.timestamp_ns,
                });
            }
            pending_ts.insert(sample.signal_id, sample.timestamp_ns);
        }
        Ok(())
    }

    /// Push one telemetry sample. Automatically seals the prior open segment on timer rollover
    /// (default 250 ms) OR seals the current segment immediately if capacity is reached.
    ///
    /// Returns up to two sealed segments (e.g. prior timer-expired segment plus immediate
    /// capacity seal when `max_segment_samples == 1`).
    pub fn push(
        &mut self,
        sample: TelemetrySample,
    ) -> Result<Vec<TelemetrySegment>, TelemetryError> {
        sample.validate()?;
        if let Some(&expected_exp10) = self.scale_by_signal.get(&sample.signal_id)
            && expected_exp10 != sample.scale_exp10
        {
            return Err(TelemetryError::ScaleMismatch {
                signal_id: sample.signal_id,
                expected_exp10,
                got_exp10: sample.scale_exp10,
            });
        }
        if let Some(&prev_ts) = self.last_ts_by_signal.get(&sample.signal_id)
            && sample.timestamp_ns < prev_ts
        {
            return Err(TelemetryError::OutOfOrderTimestamp {
                signal_id: sample.signal_id,
                prev_ts_ns: prev_ts,
                got_ts_ns: sample.timestamp_ns,
            });
        }

        let mut sealed = Vec::new();
        if let Some(first_ts) = self.first_ts_ns {
            let prospective_first = first_ts.min(sample.timestamp_ns);
            let prospective_last = self.last_ts_ns.max(sample.timestamp_ns);
            if prospective_last.saturating_sub(prospective_first) >= self.policy.seal_interval_ns
                && let Some(seg) = self.seal_open(SealReason::Timer250Ms)?
            {
                sealed.push(seg);
            }
        }

        self.scale_by_signal
            .insert(sample.signal_id, sample.scale_exp10);
        self.last_ts_by_signal
            .insert(sample.signal_id, sample.timestamp_ns);

        let col = self
            .columns
            .entry(sample.signal_id)
            .or_insert_with(|| SignalColumn {
                signal_id: sample.signal_id,
                scale_exp10: sample.scale_exp10,
                timestamps_ns: Vec::new(),
                values_scaled: Vec::new(),
                quality_flags: Vec::new(),
            });
        col.timestamps_ns.push(sample.timestamp_ns);
        col.values_scaled.push(sample.value_scaled);
        col.quality_flags.push(sample.quality_flags);

        self.first_ts_ns = Some(match self.first_ts_ns {
            Some(cur) => cur.min(sample.timestamp_ns),
            None => sample.timestamp_ns,
        });
        self.last_ts_ns = self.last_ts_ns.max(sample.timestamp_ns);
        self.open_samples = self
            .open_samples
            .checked_add(1)
            .ok_or(TelemetryError::Overflow)?;
        self.open_bytes = self
            .open_bytes
            .checked_add(ESTIMATED_BYTES_PER_SAMPLE)
            .ok_or(TelemetryError::Overflow)?;

        if (self.open_samples >= self.policy.max_segment_samples
            || self.open_bytes >= self.policy.max_segment_bytes)
            && let Some(seg) = self.seal_open(SealReason::CapacityReached)?
        {
            sealed.push(seg);
        }

        Ok(sealed)
    }

    /// Seal the currently buffered segment with the given [`SealReason`]. Returns `Ok(None)` if
    /// no samples are buffered.
    pub fn seal_open(
        &mut self,
        reason: SealReason,
    ) -> Result<Option<TelemetrySegment>, TelemetryError> {
        if self.open_samples == 0 {
            return Ok(None);
        }
        let seq = self.next_seq;
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .ok_or(TelemetryError::Overflow)?;

        let columns = core::mem::take(&mut self.columns);
        let first_ts_ns = self.first_ts_ns.take().unwrap_or(0);
        let last_ts_ns = self.last_ts_ns;
        let sample_count =
            u64::try_from(self.open_samples).map_err(|_| TelemetryError::Overflow)?;
        let estimated_bytes = self.open_bytes;
        self.open_samples = 0;
        self.open_bytes = 0;
        self.last_ts_ns = 0;

        let mut seg = TelemetrySegment {
            site_id: self.policy.site_id.clone(),
            segment_seq: seq,
            seal_reason: reason,
            first_ts_ns,
            last_ts_ns,
            sample_count,
            estimated_bytes,
            columns,
            segment_root: Digest32([0u8; 32]),
        };
        seg.segment_root = seg.compute_root()?;
        Ok(Some(seg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_evidence::RefusalCode;

    #[test]
    fn sample_scale_validation_covers_all_signed_bytes() {
        for scale_exp10 in i8::MIN..=i8::MAX {
            let sample = TelemetrySample {
                signal_id: 1,
                timestamp_ns: 100,
                value_scaled: 1,
                scale_exp10,
                quality_flags: 0,
            };
            if (-12..=12).contains(&scale_exp10) {
                sample.validate().unwrap();
            } else {
                assert_eq!(
                    sample.validate().unwrap_err().to_refusal().code,
                    RefusalCode::OutsidePhysicalDomain109.spec().code,
                    "scale {scale_exp10}"
                );
            }
        }
    }

    #[test]
    fn sealed_segment_refuses_minimum_signed_scale_with_valid_digest() {
        let mut builder = SegmentLogBuilder::new(SegmentPolicy {
            site_id: "scale-bounds".into(),
            seal_interval_ns: DEFAULT_SEAL_INTERVAL_NS,
            max_segment_samples: 10,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
        })
        .unwrap();
        builder
            .push(TelemetrySample {
                signal_id: 1,
                timestamp_ns: 100,
                value_scaled: 1,
                scale_exp10: -12,
                quality_flags: 0,
            })
            .unwrap();
        let mut segment = builder
            .seal_open(SealReason::ExplicitFlush)
            .unwrap()
            .unwrap();
        segment.verify_root().unwrap();

        segment.columns.get_mut(&1).unwrap().scale_exp10 = i8::MIN;
        segment.segment_root = segment.compute_root().unwrap();
        assert_eq!(
            segment.verify_root().unwrap_err().to_refusal().code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );
    }

    #[test]
    fn test_segment_sealing_root_verification_and_trace_refs() {
        let mut builder = SegmentLogBuilder::new(SegmentPolicy {
            site_id: "barrick_kibali".to_string(),
            seal_interval_ns: DEFAULT_SEAL_INTERVAL_NS, // 250 ms
            max_segment_samples: 100,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
        })
        .unwrap();

        // 10 Hz payload trace (100 ms spacing): t = 0, 100ms, 200ms in seg 0; t = 300ms triggers 250ms seal!
        let mut sealed = Vec::new();
        for (i, payload_kg) in [0_i64, 85_000, 178_500, 215_200].into_iter().enumerate() {
            let s = TelemetrySample {
                signal_id: 42,
                timestamp_ns: (i as u64) * 100_000_000,
                value_scaled: payload_kg,
                scale_exp10: 0,
                quality_flags: 0,
            };
            sealed.extend(builder.push(s).unwrap());
        }
        assert_eq!(sealed.len(), 1);
        assert_eq!(sealed[0].seal_reason, SealReason::Timer250Ms);
        assert_eq!(sealed[0].sample_count, 3);
        sealed[0].verify_root().unwrap();

        // Link a ledger load transition fact to samples 1..3 of segment 0.
        let tref = SegmentTraceRef {
            segment_root: sealed[0].segment_root,
            signal_id: 42,
            start_offset: 1,
            end_offset: 3,
        };
        let trace = slice_trace(&sealed[0], &tref).unwrap();
        assert_eq!(trace.len(), 2);
        assert_eq!(trace[0].value_scaled, 85_000);
        assert_eq!(trace[1].value_scaled, 178_500);

        // Tampering with a single sample fails verify_root and slice_trace with FMINE-REF-505.
        let mut tampered = sealed[0].clone();
        tampered.columns.get_mut(&42).unwrap().values_scaled[1] += 1;
        assert_eq!(
            tampered.verify_root().unwrap_err().to_refusal().code,
            RefusalCode::DigestMismatch505.spec().code
        );
        assert_eq!(
            slice_trace(&tampered, &tref).unwrap_err().to_refusal().code,
            RefusalCode::DigestMismatch505.spec().code
        );

        // Flush remaining sample.
        let tail = builder
            .seal_open(SealReason::ExplicitFlush)
            .unwrap()
            .unwrap();
        assert_eq!(tail.segment_seq, 1);
        assert_eq!(tail.sample_count, 1);
        tail.verify_root().unwrap();

        // Out-of-order timestamp refused with FMINE-REF-107; scale change refused with FMINE-REF-105.
        let ooo = TelemetrySample {
            signal_id: 42,
            timestamp_ns: 250_000_000, // < 300ms
            value_scaled: 1,
            scale_exp10: 0,
            quality_flags: 0,
        };
        assert_eq!(
            builder.push(ooo).unwrap_err().to_refusal().code,
            RefusalCode::UndeclaredUnitBasisOrTz107.spec().code
        );
        let bad_scale = TelemetrySample {
            signal_id: 42,
            timestamp_ns: 400_000_000,
            value_scaled: 1,
            scale_exp10: -2,
            quality_flags: 0,
        };
        assert_eq!(
            builder.push(bad_scale).unwrap_err().to_refusal().code,
            RefusalCode::BasisMismatch105.spec().code
        );

        // Fresh-eyes regressions:
        // 1. Re-signed segment with forged first_ts_ns/last_ts_ns or empty site_id is refused.
        let mut forged_bounds = sealed[0].clone();
        forged_bounds.last_ts_ns = 999_999_999;
        forged_bounds.segment_root = forged_bounds.compute_root().unwrap();
        assert_eq!(
            forged_bounds.verify_root().unwrap_err().to_refusal().code,
            RefusalCode::DigestMismatch505.spec().code
        );
        let mut blank_site = sealed[0].clone();
        blank_site.site_id = "  ".to_string();
        blank_site.segment_root = blank_site.compute_root().unwrap();
        assert_eq!(
            blank_site.verify_root().unwrap_err().to_refusal().code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );

        // 2. Cross-signal backward clock offset that would make span >= seal_interval_ns seals first!
        let mut b2 = SegmentLogBuilder::new(SegmentPolicy {
            site_id: "barrick_kibali".to_string(),
            seal_interval_ns: DEFAULT_SEAL_INTERVAL_NS, // 250 ms
            max_segment_samples: 100,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
        })
        .unwrap();
        assert!(
            b2.push(TelemetrySample {
                signal_id: 1,
                timestamp_ns: 500_000_000,
                value_scaled: 10,
                scale_exp10: 0,
                quality_flags: 0,
            })
            .unwrap()
            .is_empty()
        );
        // Signal 2 arrives at t = 100 ms -> prospective span = 400 ms >= 250 ms -> must seal sig 1 first!
        let cross_sealed = b2
            .push(TelemetrySample {
                signal_id: 2,
                timestamp_ns: 100_000_000,
                value_scaled: 20,
                scale_exp10: 0,
                quality_flags: 0,
            })
            .unwrap();
        assert_eq!(cross_sealed.len(), 1);
        assert_eq!(cross_sealed[0].seal_reason, SealReason::Timer250Ms);
        assert_eq!(cross_sealed[0].first_ts_ns, 500_000_000);
        assert_eq!(cross_sealed[0].last_ts_ns, 500_000_000);
        cross_sealed[0].verify_root().unwrap();
    }

    #[test]
    fn test_tels_wire_roundtrip_tamper_oom_refusal_and_fmt_col_1_export() {
        let mut builder = SegmentLogBuilder::new(SegmentPolicy {
            site_id: "barrick_nevada_cortez".to_string(),
            seal_interval_ns: 1_000_000_000,
            max_segment_samples: 100,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
        })
        .unwrap();

        let samples = [
            TelemetrySample {
                signal_id: 7,
                timestamp_ns: 1_000_000_000,
                value_scaled: 12_345, // 123.45
                scale_exp10: -2,
                quality_flags: 0,
            },
            TelemetrySample {
                signal_id: 7,
                timestamp_ns: 1_100_000_000,
                value_scaled: 20_000, // 200.00
                scale_exp10: -2,
                quality_flags: 0x0001, // flagged but valid
            },
            TelemetrySample {
                signal_id: 7,
                timestamp_ns: 1_200_000_000,
                value_scaled: 99_999, // bad sensor reading masked via 0x8000
                scale_exp10: -2,
                quality_flags: QUALITY_BAD_MASK,
            },
            TelemetrySample {
                signal_id: 19,
                timestamp_ns: 1_050_000_000,
                value_scaled: 500,
                scale_exp10: 0,
                quality_flags: 0,
            },
        ];
        for s in samples {
            assert!(builder.push(s).unwrap().is_empty());
        }
        let seg = builder
            .seal_open(SealReason::ExplicitFlush)
            .unwrap()
            .unwrap();

        // 1. Canonical TELS binary round-trip.
        let bytes = seg.to_bytes().unwrap();
        let decoded = TelemetrySegment::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, seg);
        assert_eq!(decoded.to_bytes().unwrap(), bytes);

        // 2. Single-bit tamper refusal (FMINE-REF-505).
        let mut flipped = bytes.clone();
        let mid = flipped.len() / 2;
        flipped[mid] ^= 0x01;
        assert_eq!(
            TelemetrySegment::from_bytes(&flipped)
                .unwrap_err()
                .to_refusal()
                .code,
            RefusalCode::DigestMismatch505.spec().code
        );

        // 3. Hostile OOM pre-allocation count in TELS frame must refuse before reserving.
        let mut hostile_col = Encoder::new_frame(TAG_TELEMETRY_SEGMENT, FMT_TEL_V1);
        hostile_col.try_put_str("site_a").unwrap();
        hostile_col.put_u64(0);
        hostile_col.put_u8(SealReason::ExplicitFlush.tag_byte());
        hostile_col.put_u64(0);
        hostile_col.put_u64(0);
        hostile_col.put_u64(0);
        hostile_col.put_u32(60_000); // claims 60k columns in tiny frame
        let err = TelemetrySegment::from_bytes(&hostile_col.finish()).unwrap_err();
        assert_eq!(
            err.to_refusal().code,
            RefusalCode::DigestMismatch505.spec().code
        );
        assert!(err.to_string().contains("requires at least"), "{err}");

        let mut hostile_samples = Encoder::new_frame(TAG_TELEMETRY_SEGMENT, FMT_TEL_V1);
        hostile_samples.try_put_str("site_a").unwrap();
        hostile_samples.put_u64(0);
        hostile_samples.put_u8(SealReason::ExplicitFlush.tag_byte());
        hostile_samples.put_u64(0);
        hostile_samples.put_u64(0);
        hostile_samples.put_u64(1_000_000);
        hostile_samples.put_u32(1);
        hostile_samples.put_u32(7);
        hostile_samples.put_u8(0);
        hostile_samples.put_u32(1_000_000); // claims 1M samples in tiny frame
        hostile_samples.put_fixed(&[0u8; 32]); // passes col_count guard, hits sample-count guard
        let err_s = TelemetrySegment::from_bytes(&hostile_samples.finish()).unwrap_err();
        assert_eq!(
            err_s.to_refusal().code,
            RefusalCode::DigestMismatch505.spec().code
        );
        assert!(err_s.to_string().contains("sample count"), "{err_s}");

        // 4. CELL-TEL -> FMT-COL-1 export preserves signal runs, exact physical scaling, quality
        //    qualifiers, bad-sensor validity masking, and binary FMT-COL-1 round-trip.
        let chunk = decoded.to_columnar_chunk().unwrap();
        assert_eq!(chunk.len(), 4);
        assert_eq!(chunk.hole_dict(), &["sig:0000000007", "sig:0000000019"]);
        assert!(chunk.is_valid(0));
        assert!(chunk.is_valid(1));
        assert!(!chunk.is_valid(2)); // QUALITY_BAD_MASK clears validity bit
        assert!(chunk.is_valid(3));
        assert!((chunk.value_blocks()[0].0[0] - 123.45).abs() < 1e-12);
        assert!((chunk.value_blocks()[0].0[1] - 200.0).abs() < 1e-12);
        assert!((chunk.value_blocks()[0].0[3] - 500.0).abs() < 1e-12);
        assert_eq!(chunk.from_mm_slice(), &[0, 100, 200, 50]);
        assert_eq!(chunk.to_mm_slice(), &[100, 200, 201, 51]);

        let col_bytes = chunk.to_bytes();
        let col_rt = ColumnarIntervalChunk::from_bytes(&col_bytes).unwrap();
        assert_eq!(col_rt, chunk);
    }
}
