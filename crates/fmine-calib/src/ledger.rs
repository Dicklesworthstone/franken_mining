//! Frozen forecast cohorts and append-only outcome vintages (BD-343, §10.1, §21.6).
//! Determinism: DeterministicPerIsa (canonical frames contain exact floating-point bits; scoring uses `det`).
//!
//! DESIGN: this pure kernel enforces ordering, not wall-clock authenticity. The caller must obtain record times
//! from its authority adapter; an external timestamp proof remains BD-068. Assessments seal their as-of cuts:
//! a later append cannot backdate an event into a report already produced. No missing outcome is imputed.

use std::collections::BTreeMap;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::id::{ObjectId, PrefixKind};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::norm_inv;
use fmine_units::ExactQty;

use crate::scoring::{
    MAX_EMPIRICAL_SAMPLES, SortedEmpirical, SortedWeightedEmpirical, bernoulli_log_score,
    empirical_interval, gaussian_crps_bounds, validate_weighted, weighted_empirical_interval,
};
use crate::{
    CalibrationFlag, CalibrationReport, Correlation, EffectiveCount, ForecastValue, Probability,
    Qty, ScoreError, ScoreValue, ZScore, gaussian_crps, winkler_interval_score,
};

pub mod binding;
pub mod comparison;
pub mod correction;
pub mod coverage;
pub mod cusum;
pub mod diagnostics;
pub mod investigation;
pub mod segments;
pub use coverage::{CoverageMonitorAssessment, CoverageMonitorPolicy, CoverageObservation};
pub use cusum::{CusumMonitorAssessment, CusumMonitorPolicy, CusumObservation};
pub use segments::{
    DescriptiveSummary, ForecastMetadata, ForecastSegment, SegmentAssessment, SegmentedAssessment,
};

/// Plan §21.6's floor on independent outcomes for a positive calibration claim. A policy may be stricter.
pub const MIN_CALIBRATION_N: usize = 35;

/// A frozen predictive distribution, or a guidance range whose probability level is explicitly unstated.
#[derive(Debug, Clone, PartialEq)]
pub enum ForecastPayload {
    Gaussian {
        mean: Qty<ForecastValue>,
        std_dev: Qty<ForecastValue>,
    },
    Interval {
        lo: Qty<ForecastValue>,
        hi: Qty<ForecastValue>,
        nominal: Option<Qty<Probability>>,
    },
    Quantiles {
        levels: Vec<Qty<Probability>>,
        values: Vec<Qty<ForecastValue>>,
    },
    /// An event probability, needed for bounded Brier-score assessments.
    Bernoulli { probability: Qty<Probability> },
    /// Uniform univariate predictive draws, retained in supplied order in the frozen identity.
    /// Repeated values are probability mass, not duplicate records; no joint realization semantics.
    Empirical { samples: Vec<Qty<ForecastValue>> },
    /// Complete univariate scenarios with strictly positive exact probabilities summing to one.
    /// Supplied order and exact probabilities are frozen; no normalization or resampling is implied.
    WeightedEmpirical {
        samples: Vec<Qty<ForecastValue>>,
        weights: Vec<ExactQty>,
    },
}

impl ForecastPayload {
    fn validate(&self) -> Result<(), Refusal> {
        let ok = match self {
            Self::Gaussian { mean, std_dev } => {
                let (m, s) = (mean.value(), std_dev.value());
                m.is_finite()
                    && s.is_finite()
                    && s > 0.0
                    && (m - 1.281_551_565_544_600_4 * s).is_finite()
                    && (m + 1.281_551_565_544_600_4 * s).is_finite()
            }
            Self::Interval { lo, hi, nominal } => {
                let (lo, hi) = (lo.value(), hi.value());
                lo.is_finite()
                    && hi.is_finite()
                    && lo <= hi
                    && (hi - lo).is_finite()
                    && nominal.is_none_or(|p| {
                        let p = p.value();
                        p.is_finite() && p > 0.0 && p < 1.0
                    })
            }
            Self::Quantiles { levels, values } => {
                levels.len() >= 2
                    && levels.len() == values.len()
                    && levels
                        .iter()
                        .all(|p| p.value().is_finite() && p.value() > 0.0 && p.value() < 1.0)
                    && levels.windows(2).all(|w| w[0].value() < w[1].value())
                    && values.iter().all(|x| x.value().is_finite())
                    && values.windows(2).all(|w| w[0].value() <= w[1].value())
            }
            Self::Bernoulli { probability } => {
                let p = probability.value();
                p.is_finite() && (0.0..=1.0).contains(&p)
            }
            Self::Empirical { samples } => {
                !samples.is_empty()
                    && samples.len() <= MAX_EMPIRICAL_SAMPLES
                    && samples.iter().all(|x| x.value().is_finite())
            }
            Self::WeightedEmpirical { samples, weights } => {
                validate_weighted(&raw_values(samples), weights).map_err(score_refusal)?;
                true
            }
        };
        if ok {
            Ok(())
        } else {
            Err(domain("invalid predictive distribution"))
        }
    }

    fn interval(&self, alpha: f64) -> Result<Option<(f64, f64)>, ScoreError> {
        let pair = match self {
            Self::Gaussian { mean, std_dev } => {
                // Preserve the established 80% interval's bits (the existing score oracle uses this constant).
                let z = if alpha == 0.2 {
                    1.281_551_565_544_600_4
                } else {
                    norm_inv(1.0 - alpha / 2.0)
                };
                let (m, s) = (mean.value(), std_dev.value());
                (m - z * s, m + z * s)
            }
            Self::Interval { lo, hi, nominal } => {
                if nominal.is_some_and(|p| (p.value() - (1.0 - alpha)).abs() > 1e-12) {
                    return Err(ScoreError::InvalidParameter {
                        name: "nominal_level",
                        value: Qty::new(nominal.map_or(0.0, Qty::value)),
                    });
                }
                (lo.value(), hi.value())
            }
            Self::Quantiles { levels, values } => {
                let at = |p: f64| {
                    levels
                        .iter()
                        .position(|x| (x.value() - p).abs() < 1e-12)
                        .and_then(|i| values.get(i).map(|v| v.value()))
                        .ok_or(ScoreError::InvalidParameter {
                            name: "missing_quantile_level",
                            value: Qty::new(p),
                        })
                };
                (at(alpha / 2.0)?, at(1.0 - alpha / 2.0)?)
            }
            Self::Bernoulli { .. } => return Ok(None),
            Self::Empirical { samples } => {
                let (lo, hi) = empirical_interval(&raw_values(samples), alpha)?;
                (lo.value(), hi.value())
            }
            Self::WeightedEmpirical { samples, weights } => {
                let (lo, hi) = weighted_empirical_interval(&raw_values(samples), weights, alpha)?;
                (lo.value(), hi.value())
            }
        };
        if pair.0.is_finite() && pair.1.is_finite() && (pair.1 - pair.0).is_finite() {
            Ok(Some(pair))
        } else {
            Err(ScoreError::NonFinite)
        }
    }

    fn encode(&self, enc: &mut Encoder) {
        match self {
            Self::Gaussian { mean, std_dev } => {
                enc.put_u8(0);
                floats(enc, &[mean.value(), std_dev.value()]);
            }
            Self::Interval { lo, hi, nominal } => {
                enc.put_u8(1);
                floats(enc, &[lo.value(), hi.value()]);
                optional_float(enc, nominal.map(Qty::value));
            }
            Self::Quantiles { levels, values } => {
                enc.put_u8(2);
                enc.put_u64(levels.len() as u64);
                for (p, x) in levels.iter().zip(values) {
                    floats(enc, &[p.value(), x.value()]);
                }
            }
            Self::Bernoulli { probability } => {
                enc.put_u8(3);
                floats(enc, &[probability.value()]);
            }
            Self::Empirical { samples } => {
                enc.put_u8(4);
                enc.put_u64(samples.len() as u64);
                for s in samples {
                    floats(enc, &[s.value()]);
                }
            }
            Self::WeightedEmpirical { samples, weights } => {
                enc.put_u8(5);
                enc.put_u64(samples.len() as u64);
                for (&sample, weight) in samples.iter().zip(weights) {
                    floats(enc, &[sample.value()]);
                    enc.put_i128(weight.num());
                    enc.put_i128(weight.den());
                }
            }
        }
    }
}

/// Frozen input; outcomes are separate events and never mutate this record.
#[derive(Debug, Clone, PartialEq)]
pub struct FrozenForecast {
    pub forecast_id: ObjectId,
    pub model_key: String,
    /// Prospectively declared grouping and quantity identity; absent in legacy registrations.
    pub metadata: Option<ForecastMetadata>,
    pub registered_ns: i64,
    pub freeze_time_ns: i64,
    pub payload: ForecastPayload,
}

impl FrozenForecast {
    fn encode(&self, enc: &mut Encoder) {
        enc.put_fixed(&self.forecast_id.bytes);
        enc.put_str(&self.model_key);
        enc.put_i64(self.registered_ns);
        enc.put_i64(self.freeze_time_ns);
        self.payload.encode(enc);
    }
}

/// All scoring assumptions are fixed with membership, before outcomes.
#[derive(Debug, Clone, PartialEq)]
pub struct AssessmentPolicy {
    /// Central interval tail probability (0.2 means an 80% interval).
    pub alpha: Qty<Probability>,
    pub min_calibration_n: usize,
    /// Equicorrelation range; the lower effective sample uses the upper correlation.
    pub correlation_range: (Qty<Correlation>, Qty<Correlation>),
    /// A declared physical outcome domain can bound completion scores. Observations outside it refuse.
    pub outcome_bounds: Option<(Qty<ForecastValue>, Qty<ForecastValue>)>,
    /// Opt into Gaussian CRPS extrema over `outcome_bounds`, preserving legacy assessment identities
    /// when false. Requires a finite domain and only Gaussian/empirical members, including a Gaussian.
    pub gaussian_crps_bounds: bool,
    /// Optional exact conditional coverage test. Its support and sequence are frozen before outcomes.
    pub coverage_monitor: Option<CoverageMonitorPolicy>,
    /// Optional prospectively tuned Gaussian residual change diagnostic; no implied false-alarm bound.
    pub cusum_monitor: Option<CusumMonitorPolicy>,
    /// Optional event log-loss floor in `(0, 0.5)`, frozen before outcomes. Bernoulli cohorts only.
    pub event_log_floor: Option<Qty<Probability>>,
}

impl Default for AssessmentPolicy {
    fn default() -> Self {
        Self {
            alpha: Qty::new(0.2),
            min_calibration_n: MIN_CALIBRATION_N,
            correlation_range: (Qty::new(0.0), Qty::new(0.5)),
            outcome_bounds: None,
            gaussian_crps_bounds: false,
            coverage_monitor: None,
            cusum_monitor: None,
            event_log_floor: None,
        }
    }
}

impl AssessmentPolicy {
    fn validate(&self) -> Result<(), Refusal> {
        let alpha = self.alpha.value();
        let (a, b) = (
            self.correlation_range.0.value(),
            self.correlation_range.1.value(),
        );
        if !(alpha.is_finite()
            && alpha > 0.0
            && alpha < 1.0
            && self.min_calibration_n >= MIN_CALIBRATION_N
            && a.is_finite()
            && b.is_finite()
            && a >= 0.0
            && a <= b
            && b <= 1.0)
            || self.outcome_bounds.is_some_and(|(lo, hi)| {
                !lo.value().is_finite() || !hi.value().is_finite() || lo.value() > hi.value()
            })
        {
            return Err(domain(
                "invalid frozen assessment policy; the calibration minimum must be at least 35",
            ));
        }
        if self.gaussian_crps_bounds
            && (self.outcome_bounds.is_none() || self.event_log_floor.is_some())
        {
            return Err(domain(
                "Gaussian CRPS bounds require a registered finite outcome domain and no event log policy",
            ));
        }
        if let Some(monitor) = &self.coverage_monitor {
            monitor.validate(alpha)?;
        }
        if let Some(monitor) = &self.cusum_monitor {
            monitor.validate()?;
        }
        if let Some(floor) = self.event_log_floor {
            bernoulli_log_score(0.5, true, floor.value()).map_err(score_refusal)?;
            if self.coverage_monitor.is_some() {
                return Err(domain(
                    "event log scoring and continuous interval monitoring need separate cohorts",
                ));
            }
            if self.cusum_monitor.is_some() {
                return Err(domain(
                    "event log scoring and Gaussian residual monitoring need separate cohorts",
                ));
            }
        }
        Ok(())
    }

    fn encode(&self, enc: &mut Encoder) {
        floats(
            enc,
            &[
                self.alpha.value(),
                self.correlation_range.0.value(),
                self.correlation_range.1.value(),
            ],
        );
        enc.put_u64(self.min_calibration_n as u64);
        enc.put_u8(u8::from(self.outcome_bounds.is_some()));
        if let Some((lo, hi)) = self.outcome_bounds {
            floats(enc, &[lo.value(), hi.value()]);
        }
        // DESIGN: v4 alone records this opt-in and the optional monitor's presence. Older policy
        // bytes retain their exact layout, including bounded domains with legacy Gaussian bounds.
        if self.gaussian_crps_bounds {
            enc.put_u8(1);
            enc.put_u8(u8::from(self.coverage_monitor.is_some()));
        }
        // DESIGN: absent monitoring writes no new bytes, preserving every v1 cohort identity.
        if let Some(monitor) = &self.coverage_monitor {
            monitor.encode(enc);
        }
        // DESIGN: only the opt-in v3 frame binds this floor; v1/v2 policy bytes stay unchanged.
        if let Some(floor) = self.event_log_floor {
            floats(enc, &[floor.value()]);
        }
        // DESIGN: only the opt-in COH1/v6 frame appends CUSUM; all older policy bytes stay unchanged.
        if let Some(monitor) = &self.cusum_monitor {
            monitor.encode(enc);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CohortSpec {
    pub name: String,
    pub frozen_at_ns: i64,
    pub members: Vec<ObjectId>,
    pub resolution_rule: String,
    pub eligible_sources: Vec<String>,
    pub policy: AssessmentPolicy,
}

/// The ledger exposes only shared references to its cohort records.
#[derive(Debug, Clone, PartialEq)]
pub struct Cohort {
    pub digest: Digest32,
    pub spec: CohortSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeCitation {
    pub source: String,
    pub vintage: String,
    pub locator: String,
    pub sha256: [u8; 32],
}

impl OutcomeCitation {
    fn validate(&self) -> Result<(), Refusal> {
        if self.source.trim().is_empty()
            || self.vintage.trim().is_empty()
            || self.locator.trim().is_empty()
            || self.sha256 == [0; 32]
        {
            Err(domain(
                "a published outcome needs a source, vintage, locator and SHA-256",
            ))
        } else {
            Ok(())
        }
    }

    fn encode(&self, enc: &mut Encoder) {
        enc.put_str(&self.source);
        enc.put_str(&self.vintage);
        enc.put_str(&self.locator);
        enc.put_fixed(&self.sha256);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MissingReason {
    Pending,
    NotPublished,
    Withdrawn,
    DefinitionChanged,
    Divested,
    Overdue,
}

impl MissingReason {
    fn tag(self) -> u8 {
        match self {
            Self::Pending => 0,
            Self::NotPublished => 1,
            Self::Withdrawn => 2,
            Self::DefinitionChanged => 3,
            Self::Divested => 4,
            Self::Overdue => 5,
        }
    }

    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Withdrawn | Self::DefinitionChanged | Self::Divested
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OutcomeKind {
    Published {
        value: Qty<ForecastValue>,
        citation: OutcomeCitation,
    },
    Restated {
        value: Qty<ForecastValue>,
        citation: OutcomeCitation,
        supersedes: u64,
    },
    Missing {
        reason: MissingReason,
    },
}

impl OutcomeKind {
    fn publication(&self) -> Option<(f64, &OutcomeCitation)> {
        match self {
            Self::Published { value, citation }
            | Self::Restated {
                value, citation, ..
            } => Some((value.value(), citation)),
            Self::Missing { .. } => None,
        }
    }

    fn encode(&self, enc: &mut Encoder) {
        match self {
            Self::Published { value, citation } => {
                enc.put_u8(0);
                floats(enc, &[value.value()]);
                citation.encode(enc);
            }
            Self::Restated {
                value,
                citation,
                supersedes,
            } => {
                enc.put_u8(1);
                floats(enc, &[value.value()]);
                citation.encode(enc);
                enc.put_u64(*supersedes);
            }
            Self::Missing { reason } => {
                enc.put_u8(2);
                enc.put_u8(reason.tag());
            }
        }
    }
}

/// Hash-chained event; `record_time_ns` and `availability_time_ns` are independently checked by as-of selection.
#[derive(Debug, Clone, PartialEq)]
pub struct OutcomeEvent {
    pub forecast_id: ObjectId,
    pub seq: u64,
    pub availability_time_ns: i64,
    pub record_time_ns: i64,
    pub kind: OutcomeKind,
    pub previous_digest: Digest32,
    pub digest: Digest32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OutcomeSelector {
    FirstPublished,
    LatestAsOf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberOutcome {
    Resolved {
        value: Qty<ForecastValue>,
        event_seq: u64,
        event_digest: Digest32,
        citation: OutcomeCitation,
    },
    Unresolved {
        reason: MissingReason,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemberAssessment {
    pub forecast_id: ObjectId,
    /// Also binds an explicit missing-outcome event; an inferred Pending/Overdue status has no event.
    pub selected_event: Option<(u64, Digest32)>,
    pub outcome: MemberOutcome,
}

/// Bounds on the final whole-cohort average, not a statistical confidence interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoreBounds {
    pub lower: Qty<ScoreValue>,
    /// `None` means no finite upper bound, never zero or a forecast-imputed outcome.
    pub upper: Option<Qty<ScoreValue>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoreSummary {
    pub n_scored: usize,
    pub observed_mean: Option<Qty<ScoreValue>>,
    pub whole_cohort: ScoreBounds,
}

/// A capped binary log loss in nats, retaining the predeclared floor beside its full-cohort bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventLogScoreSummary {
    pub probability_floor: Qty<Probability>,
    pub score: ScoreSummary,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverageSummary {
    pub inside: usize,
    pub observed_fraction: Option<Qty<Probability>>,
    pub whole_cohort: (Qty<Probability>, Qty<Probability>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveSampleSize {
    pub lower: Qty<EffectiveCount>,
    pub upper: Qty<EffectiveCount>,
    pub correlation_range: (Qty<Correlation>, Qty<Correlation>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssessmentSummary {
    pub n_members: usize,
    pub n_resolved: usize,
    pub n_unresolved: usize,
    pub unresolved_by_reason: BTreeMap<MissingReason, usize>,
    pub coverage: Option<CoverageSummary>,
    /// Available only when every member is Gaussian or empirical, never on a hidden subset.
    pub crps: Option<ScoreSummary>,
    /// Whether finite-domain Gaussian completion bounds were frozen before the outcomes.
    pub gaussian_crps_bounds: bool,
    pub interval_score: Option<ScoreSummary>,
    /// Available only for an all-Bernoulli cohort.
    pub brier: Option<ScoreSummary>,
    /// Available only for all-Bernoulli cohorts with a prospectively frozen probability floor.
    pub event_log: Option<EventLogScoreSummary>,
    pub effective_n: EffectiveSampleSize,
    pub mean_standardized_bias: Option<Qty<ZScore>>,
    pub flag: CalibrationFlag,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assessment {
    pub cohort: Digest32,
    pub as_of_ns: i64,
    pub selector: OutcomeSelector,
    pub per_member: Vec<MemberAssessment>,
    pub summary: AssessmentSummary,
    /// Evidence from original publications in the frozen sequence, independently of `selector`.
    pub coverage_monitor: Option<CoverageMonitorAssessment>,
    /// Original Gaussian residuals in the predeclared order, independently of `selector`.
    pub cusum_monitor: Option<CusumMonitorAssessment>,
    pub digest: Digest32,
}

#[derive(Debug, Default, Clone)]
pub struct ForecastLedger {
    records: BTreeMap<ObjectId, FrozenForecast>,
    outcomes: BTreeMap<ObjectId, Vec<OutcomeEvent>>,
    cohorts: BTreeMap<Digest32, Cohort>,
    cohort_names: BTreeMap<String, Digest32>,
    assessments: BTreeMap<(Digest32, i64, OutcomeSelector), Assessment>,
    assessed_through: BTreeMap<ObjectId, i64>,
    /// One authority chronology across forecasts, not merely separate histories for selected members.
    latest_record_ns: Option<i64>,
    sealed_through_ns: Option<i64>,
}

impl ForecastLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Compatibility registration for existing Gaussian callers. BD-343 keeps its historical ids; a cohort's
    /// digest additionally binds the full unrounded payload. New callers use `register_payload` for exact ids.
    pub fn register(
        &mut self,
        model_key: impl Into<String>,
        registered_ns: i64,
        freeze_time_ns: i64,
        mean: f64,
        std_dev: f64,
    ) -> Result<ObjectId, Refusal> {
        let model_key = model_key.into();
        let old = format!("{model_key}:{registered_ns}:{freeze_time_ns}:{mean:.8}:{std_dev:.8}");
        self.insert_forecast(FrozenForecast {
            forecast_id: ObjectId::from_canonical_bytes(PrefixKind::Forecast, old.as_bytes()),
            model_key,
            metadata: None,
            registered_ns,
            freeze_time_ns,
            payload: ForecastPayload::Gaussian {
                mean: Qty::new(mean),
                std_dev: Qty::new(std_dev),
            },
        })
    }

    /// Exact canonical registration. `freeze_time_ns` is the earliest outcome time / resolution deadline.
    pub fn register_payload(
        &mut self,
        model_key: impl Into<String>,
        registered_ns: i64,
        freeze_time_ns: i64,
        payload: ForecastPayload,
    ) -> Result<ObjectId, Refusal> {
        if registered_ns >= freeze_time_ns {
            return Err(late("registration must precede the outcome time"));
        }
        // Bound empirical allocations before building the canonical frame; admission rechecks all
        // fields before mutating the authority state.
        payload.validate()?;
        let model_key = model_key.into();
        let mut enc = Encoder::new_frame(*b"FOR2", 1);
        enc.put_str(&model_key);
        enc.put_i64(registered_ns);
        enc.put_i64(freeze_time_ns);
        payload.encode(&mut enc);
        self.insert_forecast(FrozenForecast {
            forecast_id: ObjectId::from_canonical_bytes(PrefixKind::Forecast, &enc.finish()),
            model_key,
            metadata: None,
            registered_ns,
            freeze_time_ns,
            payload,
        })
    }

    /// Registration with a complete declared segment, frozen before any outcome. Metadata is part of the
    /// new FOR2/v2 identity; omission through `register_payload` retains the original FOR2/v1 bytes.
    pub fn register_payload_with_metadata(
        &mut self,
        model_key: impl Into<String>,
        registered_ns: i64,
        freeze_time_ns: i64,
        payload: ForecastPayload,
        metadata: ForecastMetadata,
    ) -> Result<ObjectId, Refusal> {
        if registered_ns >= freeze_time_ns {
            return Err(late("registration must precede the outcome time"));
        }
        payload.validate()?;
        metadata.validate()?;
        let model_key = model_key.into();
        let mut enc = Encoder::new_frame(*b"FOR2", 2);
        enc.put_str(&model_key);
        enc.put_i64(registered_ns);
        enc.put_i64(freeze_time_ns);
        payload.encode(&mut enc);
        metadata.encode(&mut enc);
        self.insert_forecast(FrozenForecast {
            forecast_id: ObjectId::from_canonical_bytes(PrefixKind::Forecast, &enc.finish()),
            model_key,
            metadata: Some(metadata),
            registered_ns,
            freeze_time_ns,
            payload,
        })
    }

    fn insert_forecast(&mut self, record: FrozenForecast) -> Result<ObjectId, Refusal> {
        if record.registered_ns >= record.freeze_time_ns {
            return Err(late("registration must precede the outcome time"));
        }
        if record.model_key.trim().is_empty() {
            return Err(domain("forecast model key is empty"));
        }
        record.payload.validate()?;
        if let Some(metadata) = &record.metadata {
            metadata.validate()?;
        }
        if self.records.contains_key(&record.forecast_id) {
            return Err(frozen(
                "forecast id already exists; no duplicate or changed payload may replace it",
            ));
        }
        self.check_record_time(record.registered_ns)?;
        let id = record.forecast_id;
        self.latest_record_ns = Some(record.registered_ns);
        self.records.insert(id, record);
        Ok(id)
    }

    #[must_use]
    pub fn forecast(&self, id: ObjectId) -> Option<&FrozenForecast> {
        self.records.get(&id)
    }

    #[must_use]
    pub fn outcomes(&self, id: ObjectId) -> &[OutcomeEvent] {
        self.outcomes.get(&id).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn cohort(&self, id: Digest32) -> Option<&Cohort> {
        self.cohorts.get(&id)
    }

    /// Freezes a named membership set and policy before any of its outcomes are recorded or due. Sorting inputs
    /// is canonical; duplicate members are a refusal, never counted twice. An existing name cannot be reused.
    pub fn freeze_cohort(&mut self, mut spec: CohortSpec) -> Result<Digest32, Refusal> {
        spec.policy.validate()?;
        if spec.name.trim().is_empty()
            || spec.resolution_rule.trim().is_empty()
            || spec.members.is_empty()
            || spec.eligible_sources.is_empty()
            || spec.eligible_sources.iter().any(|s| s.trim().is_empty())
        {
            return Err(domain(
                "a cohort needs a name, rule, members and eligible sources",
            ));
        }
        if spec.eligible_sources.iter().any(|s| s == "legacy:uncited") {
            return Err(domain(
                "an uncited legacy outcome cannot be an eligible cohort source",
            ));
        }
        spec.members.sort();
        spec.eligible_sources.sort();
        if spec.members.windows(2).any(|w| w[0] == w[1])
            || spec.eligible_sources.windows(2).any(|w| w[0] == w[1])
        {
            return Err(domain("duplicate member or eligible source in a cohort"));
        }
        if let Some(monitor) = &spec.policy.coverage_monitor {
            monitor.validate_members(&spec.members)?;
        }
        if let Some(monitor) = &spec.policy.cusum_monitor {
            monitor.validate_members(&spec.members)?;
        }
        if self.cohort_names.contains_key(&spec.name) {
            return Err(frozen("cohort name already frozen; create a new cohort"));
        }
        let public_policy = binding::PublicResolutionPolicy::parse_resolution_rule_with_vintages(
            &spec.resolution_rule,
        )?;
        if let Some((policy, vintages)) = &public_policy {
            policy.validate_cohort(&spec)?;
            for cohort in self.cohorts.values() {
                if let Some((prior, prior_vintages)) =
                    binding::PublicResolutionPolicy::parse_resolution_rule_with_vintages(
                        &cohort.spec.resolution_rule,
                    )?
                {
                    policy.validate_shared_targets(&prior)?;
                    if *vintages != prior_vintages
                        && policy
                            .members
                            .keys()
                            .any(|id| prior.members.contains_key(id))
                    {
                        return Err(frozen(
                            "a forecast already has a different frozen public outcome-vintage policy",
                        ));
                    }
                }
            }
        }
        self.check_record_time(spec.frozen_at_ns)?;
        // DESIGN: dimensioned aggregate scores must not knowingly pool different quantities, units or
        // forecast families. Unknown legacy metadata cannot establish that compatibility retrospectively.
        let has_metadata = segments::validate_cohort_metadata(&self.records, &spec.members)?;
        let policy_version = if spec.policy.gaussian_crps_bounds {
            4
        } else if spec.policy.event_log_floor.is_some() {
            3
        } else if spec.policy.coverage_monitor.is_some() {
            2
        } else {
            1
        };
        let version = if spec.policy.cusum_monitor.is_some() {
            6
        } else if has_metadata {
            5
        } else {
            policy_version
        };
        let mut enc = Encoder::new_frame(*b"COH1", version);
        enc.put_str(&spec.name);
        enc.put_i64(spec.frozen_at_ns);
        enc.put_str(&spec.resolution_rule);
        if spec.policy.cusum_monitor.is_some() {
            // v6 binds metadata presence and the complete prior policy layout before its new extension.
            enc.put_u8(u8::from(has_metadata));
            enc.put_u8(policy_version as u8);
        } else if has_metadata {
            // The older envelope version distinguished policy layouts; v5 must retain that discriminator.
            enc.put_u8(policy_version as u8);
        }
        spec.policy.encode(&mut enc);
        enc.put_u64(spec.eligible_sources.len() as u64);
        for source in &spec.eligible_sources {
            enc.put_str(source);
        }
        enc.put_u64(spec.members.len() as u64);
        let mut bernoulli = None;
        let mut has_gaussian = false;
        for id in &spec.members {
            let rec = self
                .records
                .get(id)
                .ok_or_else(|| absent("cohort member is not registered"))?;
            if rec.registered_ns >= spec.frozen_at_ns
                || spec.frozen_at_ns >= rec.freeze_time_ns
                || !self.outcomes(*id).is_empty()
            {
                return Err(late(
                    "cohort must freeze after registration and before any outcome is due or recorded",
                ));
            }
            if let Some((policy, _)) = &public_policy {
                policy.validate_forecast(rec)?;
            }
            let event = matches!(rec.payload, ForecastPayload::Bernoulli { .. });
            has_gaussian |= matches!(rec.payload, ForecastPayload::Gaussian { .. });
            if spec.policy.gaussian_crps_bounds
                && !matches!(
                    rec.payload,
                    ForecastPayload::Gaussian { .. }
                        | ForecastPayload::Empirical { .. }
                        | ForecastPayload::WeightedEmpirical { .. }
                )
            {
                return Err(domain(
                    "Gaussian CRPS bounds require only Gaussian or empirical forecasts",
                ));
            }
            if spec.policy.event_log_floor.is_some() && !event {
                return Err(domain(
                    "event log scoring requires only Bernoulli forecasts",
                ));
            }
            if event
                && spec
                    .policy
                    .outcome_bounds
                    .is_some_and(|(lo, hi)| lo.value() > 0.0 || hi.value() < 1.0)
            {
                return Err(domain(
                    "a binary outcome domain must include both zero and one",
                ));
            }
            if bernoulli.is_some_and(|b| b != event) {
                return Err(domain(
                    "event and continuous forecasts need separate cohorts",
                ));
            }
            bernoulli = Some(event);
            rec.payload
                .interval(spec.policy.alpha.value())
                .map_err(score_refusal)?;
            if spec.policy.coverage_monitor.is_some() {
                coverage::monitor_interval(&rec.payload, spec.policy.alpha.value())?;
            }
            if spec.policy.cusum_monitor.is_some() {
                cusum::gaussian_reference(&rec.payload)?;
            }
            rec.encode(&mut enc);
            if has_metadata && let Some(metadata) = &rec.metadata {
                metadata.encode(&mut enc);
            }
        }
        if spec.policy.gaussian_crps_bounds && !has_gaussian {
            return Err(domain(
                "Gaussian CRPS bounds require at least one Gaussian forecast",
            ));
        }
        let digest = blake3_hash(&enc.finish());
        self.latest_record_ns = Some(spec.frozen_at_ns);
        self.cohort_names.insert(spec.name.clone(), digest);
        self.cohorts.insert(digest, Cohort { digest, spec });
        Ok(digest)
    }

    /// Equal times allow a batch of distinct records; an assessed cut is closed and requires a later time.
    /// Failed writes must leave both watermarks unchanged.
    fn check_record_time(&self, record_ns: i64) -> Result<(), Refusal> {
        if self.latest_record_ns.is_some_and(|t| record_ns < t)
            || self.sealed_through_ns.is_some_and(|t| record_ns <= t)
        {
            return Err(late(
                "write regresses the ledger record time or backdates an already assessed cut",
            ));
        }
        Ok(())
    }

    /// Append a publication, explicit missing status, or a cited restatement of the latest numeric vintage.
    /// Both availability and recording must follow the freeze; recording cannot precede availability, a prior
    /// event, or an already assessed cut. Source eligibility and physical bounds are enforced for every cohort.
    pub fn append_outcome(
        &mut self,
        forecast_id: ObjectId,
        availability_time_ns: i64,
        record_time_ns: i64,
        kind: OutcomeKind,
    ) -> Result<u64, Refusal> {
        let rec = self
            .records
            .get(&forecast_id)
            .ok_or_else(|| absent("outcome names an unknown forecast"))?;
        self.check_record_time(record_time_ns)?;
        if availability_time_ns <= rec.freeze_time_ns
            || record_time_ns < availability_time_ns
            || self
                .assessed_through
                .get(&forecast_id)
                .is_some_and(|t| record_time_ns <= *t)
        {
            return Err(late(
                "outcome is early, backdated, or enters an already assessed cut",
            ));
        }
        let prior = self.outcomes(forecast_id);
        if prior.last().is_some_and(|e| {
            record_time_ns <= e.record_time_ns || availability_time_ns < e.availability_time_ns
        }) {
            return Err(late("outcome timestamps regress behind a recorded event"));
        }
        let last_value = prior.iter().rev().find(|e| e.kind.publication().is_some());
        match &kind {
            OutcomeKind::Published { .. } if last_value.is_some() => {
                return Err(frozen(
                    "a later value must explicitly restate its predecessor",
                ));
            }
            OutcomeKind::Restated { supersedes, .. }
                if last_value.is_none_or(|e| e.seq != *supersedes) =>
            {
                return Err(frozen(
                    "restatement must supersede the latest numeric event of this forecast",
                ));
            }
            _ => {}
        }
        if let Some((value, citation)) = kind.publication() {
            if !value.is_finite() {
                return Err(domain("outcome must be finite"));
            }
            citation.validate()?;
            if matches!(rec.payload, ForecastPayload::Bernoulli { .. })
                && value != 0.0
                && value != 1.0
            {
                return Err(domain("an event outcome must be exactly zero or one"));
            }
            if prior
                .iter()
                .any(|e| matches!(e.kind, OutcomeKind::Missing { reason } if reason.terminal()))
            {
                return Err(frozen(
                    "withdrawal, definition change or divestment cannot be reinterpreted as the old target",
                ));
            }
            if prior
                .iter()
                .filter_map(|e| e.kind.publication())
                .any(|(_, c)| c.source == citation.source && c.vintage == citation.vintage)
            {
                return Err(frozen("a published source vintage cannot be replaced"));
            }
            for cohort in self
                .cohorts
                .values()
                .filter(|c| c.spec.members.binary_search(&forecast_id).is_ok())
            {
                if cohort
                    .spec
                    .eligible_sources
                    .binary_search(&citation.source)
                    .is_err()
                {
                    return Err(absent(
                        "outcome source is outside the cohort's frozen eligible sources",
                    ));
                }
                if let Some((policy, vintages)) =
                    binding::PublicResolutionPolicy::parse_resolution_rule_with_vintages(
                        &cohort.spec.resolution_rule,
                    )?
                {
                    vintages.validate_release(
                        policy.period,
                        &citation.vintage,
                        matches!(&kind, OutcomeKind::Restated { .. }),
                    )?;
                    if last_value
                        .and_then(|event| event.kind.publication())
                        .is_some_and(|(_, prior)| {
                            citation.vintage.as_str() <= prior.vintage.as_str()
                        })
                    {
                        return Err(frozen(
                            "a public restatement must follow the latest numeric source release",
                        ));
                    }
                }
                if cohort
                    .spec
                    .policy
                    .outcome_bounds
                    .is_some_and(|(lo, hi)| value < lo.value() || value > hi.value())
                {
                    return Err(domain(
                        "outcome is outside the cohort's predeclared physical domain",
                    ));
                }
            }
        }
        let seq = u64::try_from(prior.len())
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| domain("outcome sequence overflow"))?;
        let previous_digest = prior.last().map_or(Digest32::default(), |e| e.digest);
        let mut enc = Encoder::new_frame(*b"OUT1", 1);
        enc.put_fixed(&previous_digest.0);
        enc.put_fixed(&forecast_id.bytes);
        enc.put_u64(seq);
        enc.put_i64(availability_time_ns);
        enc.put_i64(record_time_ns);
        kind.encode(&mut enc);
        let event = OutcomeEvent {
            forecast_id,
            seq,
            availability_time_ns,
            record_time_ns,
            kind,
            previous_digest,
            digest: blake3_hash(&enc.finish()),
        };
        self.latest_record_ns = Some(record_time_ns);
        self.outcomes.entry(forecast_id).or_default().push(event);
        Ok(seq)
    }

    /// Compatibility one-shot outcome. It appends an explicitly uncited internal event, never mutates a
    /// forecast. A frozen public cohort cannot use this path: `legacy:uncited` is refused at cohort creation.
    pub fn record_outcome(
        &mut self,
        forecast_id: ObjectId,
        outcome_ns: i64,
        realized: f64,
    ) -> Result<(), Refusal> {
        if !self.outcomes(forecast_id).is_empty() {
            return Err(frozen("the outcome is already recorded"));
        }
        let mut enc = Encoder::new_frame(*b"LEG1", 1);
        floats(&mut enc, &[realized]);
        self.append_outcome(
            forecast_id,
            outcome_ns,
            outcome_ns,
            OutcomeKind::Published {
                value: Qty::new(realized),
                citation: OutcomeCitation {
                    source: "legacy:uncited".into(),
                    vintage: outcome_ns.to_string(),
                    locator: "caller-supplied; no public source claim".into(),
                    sha256: fmine_core::hash::sha256(&enc.finish()).0,
                },
            },
        )
        .map(|_| ())
    }

    /// Records an immutable assessment. `as_of_ns` is a bitemporal cut: an event must have been both available
    /// and recorded by then. Repeating the same query returns the original record, including its digest.
    pub fn assess(
        &mut self,
        cohort: Digest32,
        as_of_ns: i64,
        selector: OutcomeSelector,
    ) -> Result<&Assessment, Refusal> {
        let key = (cohort, as_of_ns, selector);
        if !self.assessments.contains_key(&key) {
            let frozen = self
                .cohorts
                .get(&cohort)
                .ok_or_else(|| absent("unknown frozen cohort"))?;
            if as_of_ns < frozen.spec.frozen_at_ns {
                return Err(late("assessment precedes the cohort freeze"));
            }
            let records: Vec<&FrozenForecast> = frozen
                .spec
                .members
                .iter()
                .filter_map(|id| self.records.get(id))
                .collect();
            if records.len() != frozen.spec.members.len() {
                return Err(absent("cohort member unavailable"));
            }
            let per_member = self.select_members(&records, as_of_ns, selector);
            let mut summary =
                summarize(&records, &per_member, &frozen.spec.policy).map_err(score_refusal)?;
            let coverage_monitor = frozen
                .spec
                .policy
                .coverage_monitor
                .as_ref()
                .map(|policy| {
                    let originals =
                        self.select_members(&records, as_of_ns, OutcomeSelector::FirstPublished);
                    coverage::assess(
                        policy,
                        frozen.spec.policy.alpha.value(),
                        &records,
                        &originals,
                    )
                })
                .transpose()?;
            let cusum_monitor = frozen
                .spec
                .policy
                .cusum_monitor
                .as_ref()
                .map(|policy| {
                    let originals =
                        self.select_members(&records, as_of_ns, OutcomeSelector::FirstPublished);
                    cusum::assess(policy, &records, &originals)
                })
                .transpose()?;
            // DESIGN: persistent coverage or change alarms preclude a positive calibration label.
            // Neither diagnostic by itself classifies overconfidence or bias; CUSUM is not an e-test.
            if summary.flag == CalibrationFlag::Calibrated
                && (coverage_monitor
                    .as_ref()
                    .is_some_and(|m| m.snapshot.alarmed())
                    || cusum_monitor.as_ref().is_some_and(|m| m.snapshot.alarmed()))
            {
                summary.flag = CalibrationFlag::Descriptive;
            }
            let mut assessment = Assessment {
                cohort,
                as_of_ns,
                selector,
                per_member,
                summary,
                coverage_monitor,
                cusum_monitor,
                digest: Digest32::default(),
            };
            assessment.digest = blake3_hash(&assessment.canonical_bytes());
            for id in &frozen.spec.members {
                self.assessed_through
                    .entry(*id)
                    .and_modify(|t| *t = (*t).max(as_of_ns))
                    .or_insert(as_of_ns);
            }
            self.sealed_through_ns = Some(
                self.sealed_through_ns
                    .map_or(as_of_ns, |old| old.max(as_of_ns)),
            );
            self.assessments.insert(key, assessment);
        }
        self.assessments
            .get(&key)
            .ok_or_else(|| absent("assessment unavailable"))
    }

    fn select_members(
        &self,
        records: &[&FrozenForecast],
        as_of: i64,
        selector: OutcomeSelector,
    ) -> Vec<MemberAssessment> {
        records
            .iter()
            .map(|rec| {
                let eligible = || {
                    self.outcomes(rec.forecast_id)
                        .iter()
                        .filter(|e| e.availability_time_ns <= as_of && e.record_time_ns <= as_of)
                };
                let selected = match selector {
                    OutcomeSelector::FirstPublished => eligible()
                        .find(|e| matches!(e.kind, OutcomeKind::Published { .. }))
                        .or_else(|| eligible().next_back()),
                    OutcomeSelector::LatestAsOf => eligible().next_back(),
                };
                let outcome = match selected {
                    Some(event) => match event.kind.publication() {
                        Some((value, citation)) => MemberOutcome::Resolved {
                            value: Qty::new(value),
                            event_seq: event.seq,
                            event_digest: event.digest,
                            citation: citation.clone(),
                        },
                        None => match event.kind {
                            OutcomeKind::Missing { reason } => MemberOutcome::Unresolved { reason },
                            _ => MemberOutcome::Unresolved {
                                reason: MissingReason::NotPublished,
                            },
                        },
                    },
                    None => MemberOutcome::Unresolved {
                        reason: if as_of > rec.freeze_time_ns {
                            MissingReason::Overdue
                        } else {
                            MissingReason::Pending
                        },
                    },
                };
                MemberAssessment {
                    forecast_id: rec.forecast_id,
                    selected_event: selected.map(|e| (e.seq, e.digest)),
                    outcome,
                }
            })
            .collect()
    }

    /// Compatibility report delegates to the same assessment engine and exposes the entire current model
    /// denominator. This is a descriptive snapshot, not a frozen cohort or an external timestamp proof.
    pub fn evaluate_model(&self, model_key: &str) -> Result<CalibrationReport, ScoreError> {
        let records: Vec<&FrozenForecast> = self
            .records
            .values()
            .filter(|r| r.model_key == model_key)
            .collect();
        self.evaluate_records(records)
    }

    // DESIGN: numerical probes retain historical reduction order without admitting invalid timestamps.
    // The complete model population is always retained; durable assessments do not use this hook.
    pub(super) fn evaluate_model_ordered_by<K: Ord>(
        &self,
        model_key: &str,
        mut key: impl FnMut(&FrozenForecast) -> K,
    ) -> Result<CalibrationReport, ScoreError> {
        let mut records: Vec<&FrozenForecast> = self
            .records
            .values()
            .filter(|r| r.model_key == model_key)
            .collect();
        records.sort_by_key(|record| key(record));
        self.evaluate_records(records)
    }

    fn evaluate_records(
        &self,
        records: Vec<&FrozenForecast>,
    ) -> Result<CalibrationReport, ScoreError> {
        if records
            .iter()
            .any(|r| !matches!(r.payload, ForecastPayload::Gaussian { .. }))
        {
            return Err(ScoreError::InvalidParameter {
                name: "evaluate_model_requires_gaussian_cohort",
                value: Qty::new(0.0),
            });
        }
        let members = self.select_members(&records, i64::MAX, OutcomeSelector::FirstPublished);
        let s = summarize(&records, &members, &AssessmentPolicy::default())?;
        Ok(CalibrationReport {
            n_members: s.n_members,
            n_scored: s.n_resolved,
            n_unresolved: s.n_unresolved,
            whole_cohort_coverage_80: s.coverage.map(|c| c.whole_cohort),
            mean_crps: s
                .crps
                .and_then(|x| x.observed_mean)
                .unwrap_or(Qty::new(0.0)),
            mean_winkler_80: s
                .interval_score
                .and_then(|x| x.observed_mean)
                .unwrap_or(Qty::new(0.0)),
            empirical_coverage_80: s
                .coverage
                .and_then(|c| c.observed_fraction)
                .unwrap_or(Qty::new(0.0)),
            mean_standardized_bias: s.mean_standardized_bias.unwrap_or(Qty::new(0.0)),
            flag: if s.n_resolved == 0 {
                CalibrationFlag::Unscored
            } else {
                CalibrationFlag::Descriptive
            },
        })
    }
}

#[derive(Default)]
struct ScoreAccumulator {
    observed: f64,
    lower: f64,
    upper: Option<f64>,
}

impl ScoreAccumulator {
    fn new() -> Self {
        Self {
            upper: Some(0.0),
            ..Self::default()
        }
    }
    fn add(&mut self, observed: Option<f64>, bounds: (f64, Option<f64>)) -> Result<(), ScoreError> {
        if let Some(value) = observed {
            self.observed = finite(self.observed + finite(value)?)?;
        }
        self.lower = finite(self.lower + finite(bounds.0)?)?;
        self.upper = match (self.upper, bounds.1) {
            (Some(a), Some(b)) => Some(finite(a + finite(b)?)?),
            _ => None,
        };
        Ok(())
    }
    fn finish(&self, n: usize, scored: usize) -> ScoreSummary {
        ScoreSummary {
            n_scored: scored,
            observed_mean: (scored > 0).then(|| Qty::new(self.observed / scored as f64)),
            whole_cohort: ScoreBounds {
                lower: Qty::new(self.lower / n as f64),
                upper: self.upper.map(|u| Qty::new(u / n as f64)),
            },
        }
    }
}

fn summarize(
    records: &[&FrozenForecast],
    members: &[MemberAssessment],
    policy: &AssessmentPolicy,
) -> Result<AssessmentSummary, ScoreError> {
    let n = records.len();
    let alpha = policy.alpha.value();
    let outcome_bounds = policy
        .outcome_bounds
        .map(|(lo, hi)| (lo.value(), hi.value()));
    let mut missing = BTreeMap::new();
    let mut resolved = 0;
    let mut inside = 0;
    let mut z_sum = 0.0;
    let mut crps = ScoreAccumulator::new();
    let mut interval = ScoreAccumulator::new();
    let mut brier = ScoreAccumulator::new();
    let mut event_log = ScoreAccumulator::new();
    let all_gaussian = n > 0
        && records
            .iter()
            .all(|r| matches!(r.payload, ForecastPayload::Gaussian { .. }));
    let all_crps = n > 0
        && records.iter().all(|r| {
            matches!(
                r.payload,
                ForecastPayload::Gaussian { .. }
                    | ForecastPayload::Empirical { .. }
                    | ForecastPayload::WeightedEmpirical { .. }
            )
        });
    let events = n > 0
        && records
            .iter()
            .all(|r| matches!(r.payload, ForecastPayload::Bernoulli { .. }));
    let has_nominal = records
        .iter()
        .all(|r| !matches!(r.payload, ForecastPayload::Interval { nominal: None, .. }));
    let has_weighted = records
        .iter()
        .any(|r| matches!(r.payload, ForecastPayload::WeightedEmpirical { .. }));
    for (rec, member) in records.iter().zip(members) {
        let y = match &member.outcome {
            MemberOutcome::Resolved { value, .. } => {
                resolved += 1;
                Some(value.value())
            }
            MemberOutcome::Unresolved { reason } => {
                *missing.entry(*reason).or_default() += 1;
                None
            }
        };
        let empirical = if let ForecastPayload::Empirical { samples } = &rec.payload {
            Some(SortedEmpirical::new(&raw_values(samples))?)
        } else {
            None
        };
        let weighted = if let ForecastPayload::WeightedEmpirical { samples, weights } = &rec.payload
        {
            Some(SortedWeightedEmpirical::new(&raw_values(samples), weights)?)
        } else {
            None
        };
        let forecast_interval = if let Some(empirical) = &empirical {
            Some(empirical.interval(alpha)?)
        } else if let Some(weighted) = &weighted {
            Some(weighted.interval(alpha)?)
        } else {
            rec.payload.interval(alpha)?
        };
        if let Some((lo, hi)) = forecast_interval {
            let score = y
                .map(|v| winkler_interval_score(lo, hi, alpha, v).map(Qty::value))
                .transpose()?;
            if y.is_some_and(|v| lo <= v && v <= hi) {
                inside += 1;
            }
            let bounds = if let Some(s) = score {
                (s, Some(s))
            } else if let Some((yl, yu)) = outcome_bounds {
                let left = winkler_interval_score(lo, hi, alpha, yl)?.value();
                let right = winkler_interval_score(lo, hi, alpha, yu)?.value();
                let min = if yu < lo {
                    right
                } else if yl > hi {
                    left
                } else {
                    hi - lo
                };
                (min, Some(left.max(right)))
            } else {
                (hi - lo, None)
            };
            interval.add(score, bounds)?;
        }
        if let ForecastPayload::Gaussian { mean, std_dev } = rec.payload {
            let (mean, std_dev) = (mean.value(), std_dev.value());
            let score = y
                .map(|v| gaussian_crps(mean, std_dev, v).map(Qty::value))
                .transpose()?;
            if let Some(y) = y {
                z_sum = finite(z_sum + finite((y - mean) / std_dev)?)?;
            }
            let bounds = if let Some(score) = score {
                (score, Some(score))
            } else if policy.gaussian_crps_bounds {
                let domain = outcome_bounds.ok_or(ScoreError::InvalidParameter {
                    name: "gaussian_crps_bounds_requires_domain",
                    value: Qty::new(0.0),
                })?;
                let (lower, upper) = gaussian_crps_bounds(mean, std_dev, domain)?;
                (lower, Some(upper))
            } else {
                // DESIGN: older frozen policies keep their original conservative summary bytes.
                (0.0, None)
            };
            crps.add(score, bounds)?;
        }
        if let Some(empirical) = empirical {
            let score = y.map(|value| empirical.crps(value)).transpose()?;
            let bounds = if let Some(score) = score {
                (score, Some(score))
            } else {
                empirical.bounds(outcome_bounds)?
            };
            crps.add(score, bounds)?;
        }
        if let Some(weighted) = weighted {
            let score = y.map(|value| weighted.crps(value)).transpose()?;
            let bounds = if let Some(score) = score {
                (score, Some(score))
            } else {
                weighted.bounds(outcome_bounds)?
            };
            crps.add(score, bounds)?;
        }
        if let ForecastPayload::Bernoulli { probability } = rec.payload {
            let p = probability.value();
            let loss0 = p * p;
            let loss1 = (1.0 - p) * (1.0 - p);
            let score = y.map(|v| if v == 0.0 { loss0 } else { loss1 });
            brier.add(
                score,
                score.map_or((loss0.min(loss1), Some(loss0.max(loss1))), |s| (s, Some(s))),
            )?;
            if let Some(floor) = policy.event_log_floor {
                let f = floor.value();
                let loss0 = bernoulli_log_score(p, false, f)?.value();
                let loss1 = bernoulli_log_score(p, true, f)?.value();
                let score = y.map(|v| if v == 0.0 { loss0 } else { loss1 });
                event_log.add(
                    score,
                    score.map_or((loss0.min(loss1), Some(loss0.max(loss1))), |s| (s, Some(s))),
                )?;
            }
        }
    }
    let n_unresolved = n - resolved;
    let coverage = (n > 0 && !events).then(|| CoverageSummary {
        inside,
        observed_fraction: (resolved > 0).then(|| Qty::new(inside as f64 / resolved as f64)),
        whole_cohort: (
            Qty::new(inside as f64 / n as f64),
            Qty::new((inside + n_unresolved) as f64 / n as f64),
        ),
    });
    let effective = |rho: f64| {
        if resolved == 0 {
            0.0
        } else {
            resolved as f64 / (1.0 + (resolved - 1) as f64 * rho)
        }
    };
    let effective_lower = effective(policy.correlation_range.1.value());
    let effective_n = EffectiveSampleSize {
        lower: Qty::new(effective_lower),
        upper: Qty::new(effective(policy.correlation_range.0.value())),
        correlation_range: policy.correlation_range,
    };
    let bias = (all_gaussian && resolved > 0).then(|| z_sum / resolved as f64);
    let flag = if resolved == 0 {
        CalibrationFlag::Unscored
    } else if events
        // Declared discrete mass does not establish calibrated scenario probabilities, and inclusive
        // interval coverage need not equal 1-alpha. Keep the new scenario capability descriptive.
        || has_weighted
        || !has_nominal
        || n_unresolved > 0
        || effective_lower < policy.min_calibration_n as f64
    {
        CalibrationFlag::Descriptive
    } else if bias.is_some_and(|b| b.abs() > 0.5) {
        CalibrationFlag::Biased
    } else {
        let cov = inside as f64 / resolved as f64;
        if cov < 1.0 - alpha - 0.15 {
            CalibrationFlag::Overconfident
        } else if cov > 1.0 - alpha + 0.15 {
            CalibrationFlag::Descriptive
        } else {
            CalibrationFlag::Calibrated
        }
    };
    Ok(AssessmentSummary {
        n_members: n,
        n_resolved: resolved,
        n_unresolved,
        unresolved_by_reason: missing,
        coverage,
        crps: all_crps.then(|| crps.finish(n, resolved)),
        gaussian_crps_bounds: policy.gaussian_crps_bounds,
        interval_score: (n > 0 && !events).then(|| interval.finish(n, resolved)),
        brier: events.then(|| brier.finish(n, resolved)),
        event_log: policy
            .event_log_floor
            .filter(|_| events)
            .map(|floor| EventLogScoreSummary {
                probability_floor: floor,
                score: event_log.finish(n, resolved),
            }),
        effective_n,
        mean_standardized_bias: bias.map(Qty::new),
        flag,
    })
}

impl Assessment {
    /// Canonical report body, suitable for retaining beside its digest. It commits to the frozen inputs, policy,
    /// selected event hashes, all unresolved reasons, every score and the complete denominator.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let prior_version = if self.summary.gaussian_crps_bounds {
            4
        } else if self.summary.event_log.is_some() {
            3
        } else if self.coverage_monitor.is_some() {
            2
        } else {
            1
        };
        let version = if self.cusum_monitor.is_some() {
            5
        } else {
            prior_version
        };
        let mut enc = Encoder::new_frame(*b"ASM1", version);
        if self.cusum_monitor.is_some() {
            enc.put_u8(prior_version as u8);
        }
        enc.put_fixed(&self.cohort.0);
        enc.put_i64(self.as_of_ns);
        enc.put_u8(match self.selector {
            OutcomeSelector::FirstPublished => 0,
            OutcomeSelector::LatestAsOf => 1,
        });
        enc.put_u64(self.per_member.len() as u64);
        for member in &self.per_member {
            member.encode(&mut enc);
        }
        let s = &self.summary;
        for n in [s.n_members, s.n_resolved, s.n_unresolved] {
            enc.put_u64(n as u64);
        }
        enc.put_u64(s.unresolved_by_reason.len() as u64);
        for (reason, n) in &s.unresolved_by_reason {
            enc.put_u8(reason.tag());
            enc.put_u64(*n as u64);
        }
        enc.put_u8(u8::from(s.coverage.is_some()));
        if let Some(c) = s.coverage {
            enc.put_u64(c.inside as u64);
            optional_float(&mut enc, c.observed_fraction.map(Qty::value));
            floats(
                &mut enc,
                &[c.whole_cohort.0.value(), c.whole_cohort.1.value()],
            );
        }
        for score in [s.crps, s.interval_score, s.brier] {
            enc.put_u8(u8::from(score.is_some()));
            if let Some(score) = score {
                enc.put_u64(score.n_scored as u64);
                optional_float(&mut enc, score.observed_mean.map(Qty::value));
                floats(&mut enc, &[score.whole_cohort.lower.value()]);
                optional_float(&mut enc, score.whole_cohort.upper.map(Qty::value));
            }
        }
        floats(
            &mut enc,
            &[
                s.effective_n.lower.value(),
                s.effective_n.upper.value(),
                s.effective_n.correlation_range.0.value(),
                s.effective_n.correlation_range.1.value(),
            ],
        );
        optional_float(&mut enc, s.mean_standardized_bias.map(Qty::value));
        enc.put_u8(match s.flag {
            CalibrationFlag::Unscored => 0,
            CalibrationFlag::Descriptive => 1,
            CalibrationFlag::Calibrated => 2,
            CalibrationFlag::Overconfident => 3,
            CalibrationFlag::Biased => 4,
        });
        if self.summary.gaussian_crps_bounds {
            enc.put_u8(1);
            enc.put_u8(u8::from(self.coverage_monitor.is_some()));
        }
        // DESIGN: no extension marker in v1; monitoring without v4 bounds selects the v2 frame.
        if let Some(monitor) = &self.coverage_monitor {
            monitor.encode(&mut enc);
        }
        if let Some(log) = s.event_log {
            floats(&mut enc, &[log.probability_floor.value()]);
            enc.put_u64(log.score.n_scored as u64);
            optional_float(&mut enc, log.score.observed_mean.map(Qty::value));
            floats(&mut enc, &[log.score.whole_cohort.lower.value()]);
            optional_float(&mut enc, log.score.whole_cohort.upper.map(Qty::value));
        }
        if let Some(monitor) = &self.cusum_monitor {
            monitor.encode(&mut enc);
        }
        enc.finish()
    }
}

impl MemberAssessment {
    fn encode(&self, enc: &mut Encoder) {
        enc.put_fixed(&self.forecast_id.bytes);
        enc.put_u8(u8::from(self.selected_event.is_some()));
        if let Some((seq, digest)) = self.selected_event {
            enc.put_u64(seq);
            enc.put_fixed(&digest.0);
        }
        match &self.outcome {
            MemberOutcome::Resolved {
                value,
                event_seq,
                event_digest,
                citation,
            } => {
                enc.put_u8(0);
                floats(enc, &[value.value()]);
                enc.put_u64(*event_seq);
                enc.put_fixed(&event_digest.0);
                citation.encode(enc);
            }
            MemberOutcome::Unresolved { reason } => {
                enc.put_u8(1);
                enc.put_u8(reason.tag());
            }
        }
    }
}

fn raw_values<U: Copy>(values: &[Qty<U>]) -> Vec<f64> {
    values.iter().map(|x| x.value()).collect()
}
fn floats(enc: &mut Encoder, values: &[f64]) {
    for x in values {
        enc.put_u64(x.to_bits());
    }
}
fn optional_float(enc: &mut Encoder, x: Option<f64>) {
    enc.put_u8(u8::from(x.is_some()));
    if let Some(x) = x {
        floats(enc, &[x]);
    }
}
fn finite(x: f64) -> Result<f64, ScoreError> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(ScoreError::NonFinite)
    }
}
fn domain(what: &str) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, what)
}
fn late(what: &str) -> Refusal {
    Refusal::new(RefusalCode::LateRegistration206, what)
}
fn frozen(what: &str) -> Refusal {
    Refusal::new(RefusalCode::FrozenRecordMutation507, what)
}
fn absent(what: &str) -> Refusal {
    Refusal::new(RefusalCode::NoClaimInDomain201, what)
}
fn score_refusal(error: ScoreError) -> Refusal {
    domain(&format!("cohort score refused: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::parse_hex32;

    fn citation(vintage: &str) -> OutcomeCitation {
        OutcomeCitation {
            source: "synthetic".into(),
            vintage: vintage.into(),
            locator: "synthetic:outcome".into(),
            sha256: fmine_core::hash::sha256(vintage.as_bytes()).0,
        }
    }

    fn published(value: f64) -> OutcomeKind {
        OutcomeKind::Published {
            value: Qty::new(value),
            citation: citation("v1"),
        }
    }

    fn make_cohort(
        payloads: Vec<ForecastPayload>,
        policy: AssessmentPolicy,
    ) -> (ForecastLedger, Digest32, Vec<ObjectId>) {
        let mut ledger = ForecastLedger::new();
        let ids = payloads
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                ledger
                    .register_payload(format!("model:{i}"), 1, 100, p)
                    .expect("forecast")
            })
            .collect::<Vec<_>>();
        let cohort = ledger
            .freeze_cohort(CohortSpec {
                name: "synthetic cohort".into(),
                frozen_at_ns: 2,
                members: ids.clone(),
                resolution_rule: "synthetic outcomes, same quantity and support".into(),
                eligible_sources: vec!["synthetic".into()],
                policy,
            })
            .expect("freeze");
        (ledger, cohort, ids)
    }

    fn interval() -> ForecastPayload {
        ForecastPayload::Interval {
            lo: Qty::new(0.0),
            hi: Qty::new(1.0),
            nominal: Some(Qty::new(0.8)),
        }
    }

    #[test]
    fn event_log_completion_bounds_match_all_binary_completions() {
        let probabilities = [0.0_f64, 0.125, 0.25, 0.5, 0.75, 1.0];
        for observed in 0..=probabilities.len() {
            let (mut ledger, cohort, ids) = make_cohort(
                probabilities
                    .iter()
                    .map(|p| ForecastPayload::Bernoulli {
                        probability: Qty::new(*p),
                    })
                    .collect(),
                AssessmentPolicy {
                    event_log_floor: Some(Qty::new(0.01)),
                    ..AssessmentPolicy::default()
                },
            );
            for (i, id) in ids[..observed].iter().enumerate() {
                ledger
                    .append_outcome(*id, 101, 102, published((i % 2) as f64))
                    .unwrap();
            }
            let report = ledger
                .assess(cohort, 103, OutcomeSelector::FirstPublished)
                .unwrap();
            let log = report.summary.event_log.unwrap();
            let mut minimum = f64::INFINITY;
            let mut maximum = f64::NEG_INFINITY;
            for completion in 0..(1 << (probabilities.len() - observed)) {
                let total = probabilities
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let occurred = if i < observed {
                            i % 2 == 1
                        } else {
                            completion & (1 << (i - observed)) != 0
                        };
                        -(if occurred { *p } else { 1.0 - p }).max(0.01).ln()
                    })
                    .sum::<f64>()
                    / probabilities.len() as f64;
                minimum = minimum.min(total);
                maximum = maximum.max(total);
            }
            assert_eq!(log.probability_floor.value(), 0.01);
            assert_eq!(log.score.n_scored, observed);
            assert_eq!(log.score.observed_mean.is_none(), observed == 0);
            assert!((log.score.whole_cohort.lower.value() - minimum).abs() < 2e-14);
            assert!((log.score.whole_cohort.upper.unwrap().value() - maximum).abs() < 2e-14);
            assert_eq!(report.summary.n_members, probabilities.len());
            assert_eq!(report.summary.n_unresolved, probabilities.len() - observed);
            assert!(report.summary.brier.is_some());
            assert_eq!(
                report.summary.flag,
                if observed == 0 {
                    CalibrationFlag::Unscored
                } else {
                    CalibrationFlag::Descriptive
                }
            );
        }
    }

    #[test]
    fn event_log_floor_is_frozen_and_restatements_preserve_old_assessments() {
        let build = |floor: Option<f64>| {
            make_cohort(
                vec![ForecastPayload::Bernoulli {
                    probability: Qty::new(0.0),
                }],
                AssessmentPolicy {
                    event_log_floor: floor.map(Qty::new),
                    ..AssessmentPolicy::default()
                },
            )
        };
        let (mut ledger, cohort, ids) = build(Some(0.01));
        let (_, changed, changed_ids) = build(Some(0.02));
        let (mut legacy, legacy_cohort, legacy_ids) = build(None);
        assert_eq!(
            ids, changed_ids,
            "a scoring floor must not rewrite the frozen probability"
        );
        assert_eq!(ids, legacy_ids);
        assert_ne!(cohort, changed);
        assert_ne!(cohort, legacy_cohort);
        ledger
            .append_outcome(ids[0], 101, 102, published(1.0))
            .unwrap();
        legacy
            .append_outcome(ids[0], 101, 102, published(1.0))
            .unwrap();
        let original = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .unwrap()
            .clone();
        let old = legacy
            .assess(legacy_cohort, 103, OutcomeSelector::FirstPublished)
            .unwrap();
        assert!(old.summary.event_log.is_none());
        assert_eq!(old.summary.brier, original.summary.brier);
        assert!(
            (original
                .summary
                .event_log
                .unwrap()
                .score
                .observed_mean
                .unwrap()
                .value()
                - 100.0_f64.ln())
            .abs()
                < 1e-14
        );
        ledger
            .append_outcome(
                ids[0],
                104,
                105,
                OutcomeKind::Restated {
                    value: Qty::new(0.0),
                    citation: citation("v2"),
                    supersedes: 1,
                },
            )
            .unwrap();
        let latest = ledger
            .assess(cohort, 106, OutcomeSelector::LatestAsOf)
            .unwrap()
            .clone();
        assert_eq!(
            latest.summary.event_log.unwrap().score.observed_mean,
            Some(Qty::new(0.0))
        );
        assert_ne!(original.digest, latest.digest);
        assert_eq!(
            ledger
                .assess(cohort, 103, OutcomeSelector::FirstPublished)
                .unwrap(),
            &original
        );
        let again = ledger
            .assess(cohort, 106, OutcomeSelector::FirstPublished)
            .unwrap();
        assert_eq!(again.summary.event_log, original.summary.event_log);
        let mut altered = original.clone();
        altered
            .summary
            .event_log
            .as_mut()
            .unwrap()
            .probability_floor = Qty::new(0.02);
        assert_ne!(blake3_hash(&altered.canonical_bytes()), original.digest);
    }

    #[test]
    fn invalid_event_log_policy_refuses_without_advancing_authority_time() {
        let (mut ledger, cohort, _) = make_cohort(vec![interval()], AssessmentPolicy::default());
        let mut spec = ledger.cohort(cohort).unwrap().spec.clone();
        spec.name = "bad log floor".into();
        spec.frozen_at_ns = 99;
        for floor in [0.0, -0.1, 0.5, 1.0, f64::NAN, f64::INFINITY] {
            spec.policy.event_log_floor = Some(Qty::new(floor));
            assert!(ledger.freeze_cohort(spec.clone()).is_err());
        }
        spec.policy.event_log_floor = Some(Qty::new(0.01));
        assert!(
            ledger.freeze_cohort(spec.clone()).is_err(),
            "continuous members cannot be event-scored"
        );
        spec.policy.event_log_floor = None;
        spec.frozen_at_ns = 3;
        ledger.freeze_cohort(spec).unwrap();
    }

    #[test]
    fn whole_cohort_denominator_keeps_missing_outcomes() {
        let (mut ledger, cohort, ids) =
            make_cohort(vec![interval(); 10], AssessmentPolicy::default());
        for (i, id) in ids[..8].iter().enumerate() {
            ledger
                .append_outcome(*id, 101, 102, published(if i < 7 { 0.5 } else { 2.0 }))
                .expect("outcome");
        }
        ledger
            .append_outcome(
                ids[8],
                101,
                102,
                OutcomeKind::Missing {
                    reason: MissingReason::Divested,
                },
            )
            .expect("missing");
        let a = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("assessment");
        assert_eq!(
            (
                a.summary.n_members,
                a.summary.n_resolved,
                a.summary.n_unresolved
            ),
            (10, 8, 2)
        );
        let c = a.summary.coverage.expect("coverage");
        assert_eq!(c.observed_fraction, Some(Qty::new(7.0 / 8.0)));
        assert_eq!(c.whole_cohort, (Qty::new(0.7), Qty::new(0.9)));
        assert_eq!(a.summary.unresolved_by_reason[&MissingReason::Divested], 1);
        assert_eq!(a.summary.unresolved_by_reason[&MissingReason::Overdue], 1);
        assert_eq!(a.summary.flag, CalibrationFlag::Descriptive);
        assert_eq!(
            a.summary.interval_score.expect("score").whole_cohort.upper,
            None
        );
    }

    #[test]
    fn e474_first_publication_and_restatement_are_distinct_assessments() {
        // FACT: independently captured cells in planning/research/W1_barrick_mine_stats.md, W1-DR-08 / E474.
        // SHA-256s are the registered source bytes, not output from this scorer. The forecast is synthetic.
        let original = OutcomeCitation {
            source: "Barrick_Q1_2024_Mine_Stats.xlsx".into(),
            vintage: "2024Q1".into(),
            locator: "Q1_2024:QTD!G23".into(),
            sha256: parse_hex32("e2e1243ec0549f4c487c773869876e2acade401a0b6cd1141adf4b9296aec840")
                .expect("digest"),
        };
        let restatement = OutcomeCitation {
            source: "Barrick_Q1_2025_Mine_Stats.xlsx".into(),
            vintage: "2025Q1".into(),
            locator: "Q1_2025:QTD!N22".into(),
            sha256: parse_hex32("ec5158f8b4624643ee83d0099e4f3354dc550729ebb443a2dbfacfc29315998b")
                .expect("digest"),
        };
        let mut ledger = ForecastLedger::new();
        let fid = ledger
            .register_payload(
                "synthetic AISC interval",
                1,
                100,
                ForecastPayload::Interval {
                    lo: Qty::new(1476.0),
                    hi: Qty::new(1490.0),
                    nominal: Some(Qty::new(0.8)),
                },
            )
            .expect("forecast");
        let cohort = ledger
            .freeze_cohort(CohortSpec {
                name: "E474 synthetic forecast".into(),
                frozen_at_ns: 2,
                members: vec![fid],
                resolution_rule: "Total Gold 2024Q1 AISC, US$/oz sold".into(),
                eligible_sources: vec![original.source.clone(), restatement.source.clone()],
                policy: AssessmentPolicy::default(),
            })
            .expect("cohort");
        let first_seq = ledger
            .append_outcome(
                fid,
                101,
                102,
                OutcomeKind::Published {
                    value: Qty::new(1479.0),
                    citation: original,
                },
            )
            .expect("first");
        let before = ledger
            .assess(cohort, 150, OutcomeSelector::LatestAsOf)
            .expect("before")
            .clone();
        assert_eq!(before.summary.coverage.expect("coverage").inside, 1);
        ledger
            .append_outcome(
                fid,
                201,
                202,
                OutcomeKind::Restated {
                    value: Qty::new(1474.0),
                    citation: restatement,
                    supersedes: first_seq,
                },
            )
            .expect("restated");
        let first = ledger
            .assess(cohort, 250, OutcomeSelector::FirstPublished)
            .expect("original selector")
            .clone();
        let latest = ledger
            .assess(cohort, 250, OutcomeSelector::LatestAsOf)
            .expect("latest selector")
            .clone();
        assert_eq!(first.summary.coverage.expect("coverage").inside, 1);
        assert_eq!(latest.summary.coverage.expect("coverage").inside, 0);
        assert_eq!(
            first.summary.interval_score.expect("score").observed_mean,
            Some(Qty::new(14.0))
        );
        assert_eq!(
            latest.summary.interval_score.expect("score").observed_mean,
            Some(Qty::new(34.0))
        );
        assert_ne!(first.digest, latest.digest);
        let replay = ledger
            .assess(cohort, 150, OutcomeSelector::LatestAsOf)
            .expect("as-of replay");
        assert_eq!(replay.canonical_bytes(), before.canonical_bytes());
        assert_eq!(replay.digest, before.digest);
        assert_eq!(
            ledger.outcomes(fid)[1].previous_digest,
            ledger.outcomes(fid)[0].digest
        );
    }

    #[test]
    fn as_of_requires_recorded_and_available_and_rejects_backdating() {
        let (mut ledger, cohort, ids) = make_cohort(vec![interval()], AssessmentPolicy::default());
        ledger
            .append_outcome(ids[0], 101, 200, published(0.5))
            .expect("delayed recording");
        let before = ledger
            .assess(cohort, 150, OutcomeSelector::FirstPublished)
            .expect("as-of");
        assert_eq!(before.summary.n_resolved, 0);
        assert_eq!(
            before.summary.unresolved_by_reason[&MissingReason::Overdue],
            1
        );
        let after = ledger
            .assess(cohort, 200, OutcomeSelector::FirstPublished)
            .expect("recorded");
        assert_eq!(after.summary.n_resolved, 1);
        let bad = ledger
            .append_outcome(
                ids[0],
                151,
                199,
                OutcomeKind::Restated {
                    value: Qty::new(2.0),
                    citation: citation("v2"),
                    supersedes: 1,
                },
            )
            .expect_err("record time regresses");
        assert_eq!(bad.code, "FMINE-REF-206");
        let (mut other, cohort, ids) = make_cohort(vec![interval()], AssessmentPolicy::default());
        other
            .assess(cohort, 200, OutcomeSelector::FirstPublished)
            .expect("missing report");
        assert_eq!(
            other
                .append_outcome(ids[0], 151, 199, published(0.5))
                .expect_err("sealed cut")
                .code,
            "FMINE-REF-206"
        );
        other
            .append_outcome(ids[0], 151, 201, published(0.5))
            .expect("late recording preserves old report");
        assert_eq!(
            other
                .assess(cohort, 200, OutcomeSelector::FirstPublished)
                .expect("old report")
                .summary
                .n_resolved,
            0
        );
        assert_eq!(
            other
                .assess(cohort, 201, OutcomeSelector::FirstPublished)
                .expect("new report")
                .summary
                .n_resolved,
            1
        );
    }

    #[test]
    fn frozen_membership_sources_and_supersession_fail_closed() {
        let (mut ledger, cohort, ids) = make_cohort(vec![interval()], AssessmentPolicy::default());
        let frozen_spec = ledger.cohort(cohort).expect("cohort").spec.clone();
        assert_eq!(
            ledger
                .freeze_cohort(frozen_spec.clone())
                .expect_err("no mutation")
                .code,
            "FMINE-REF-507"
        );
        let mut changed = frozen_spec.clone();
        changed.name = "late cohort".into();
        changed.frozen_at_ns = 100;
        assert_eq!(
            ledger.freeze_cohort(changed).expect_err("late freeze").code,
            "FMINE-REF-206"
        );
        let mut bad_source = citation("v1");
        bad_source.source = "unregistered".into();
        assert_eq!(
            ledger
                .append_outcome(
                    ids[0],
                    101,
                    102,
                    OutcomeKind::Published {
                        value: Qty::new(0.5),
                        citation: bad_source,
                    }
                )
                .expect_err("source")
                .code,
            "FMINE-REF-201"
        );
        assert!(ledger.outcomes(ids[0]).is_empty());
        assert_eq!(
            ledger
                .record_outcome(ids[0], 102, 0.5)
                .expect_err("uncited legacy outcome")
                .code,
            "FMINE-REF-201"
        );
        assert_eq!(
            ledger
                .append_outcome(ids[0], 100, 102, published(0.5))
                .expect_err("early outcome")
                .code,
            "FMINE-REF-206"
        );
        assert_eq!(
            ledger
                .append_outcome(ids[0], 102, 101, published(0.5))
                .expect_err("recorded before availability")
                .code,
            "FMINE-REF-206"
        );
        ledger
            .append_outcome(ids[0], 101, 102, published(0.5))
            .expect("first");
        assert_eq!(
            ledger
                .append_outcome(ids[0], 103, 104, published(2.0))
                .expect_err("silent replacement")
                .code,
            "FMINE-REF-507"
        );
        assert_eq!(
            ledger
                .append_outcome(
                    ids[0],
                    103,
                    104,
                    OutcomeKind::Restated {
                        value: Qty::new(2.0),
                        citation: citation("v2"),
                        supersedes: 99,
                    }
                )
                .expect_err("wrong predecessor")
                .code,
            "FMINE-REF-507"
        );
        let mut new = frozen_spec;
        new.name = "selected after outcome".into();
        assert_eq!(
            ledger
                .freeze_cohort(new)
                .expect_err("selection after outcome")
                .code,
            "FMINE-REF-206"
        );
        ledger
            .append_outcome(
                ids[0],
                103,
                104,
                OutcomeKind::Missing {
                    reason: MissingReason::DefinitionChanged,
                },
            )
            .expect("changed target");
        assert_eq!(
            ledger
                .append_outcome(
                    ids[0],
                    105,
                    106,
                    OutcomeKind::Restated {
                        value: Qty::new(2.0),
                        citation: citation("v2"),
                        supersedes: 1,
                    }
                )
                .expect_err("no implicit target fallback")
                .code,
            "FMINE-REF-507"
        );
    }

    #[test]
    fn coverage_and_brier_bounds_match_exhaustive_binary_completions_to_twelve_members() {
        for n in 1..=12 {
            let observed = n / 2;
            for prefix in 0..(1usize << observed) {
                let probs: Vec<f64> = (0..n).map(|i| (i + 1) as f64 / (n + 1) as f64).collect();
                let (mut events, ec, eids) = make_cohort(
                    probs
                        .iter()
                        .map(|p| ForecastPayload::Bernoulli {
                            probability: Qty::new(*p),
                        })
                        .collect(),
                    AssessmentPolicy::default(),
                );
                let (mut ranges, rc, rids) =
                    make_cohort(vec![interval(); n], AssessmentPolicy::default());
                for i in 0..observed {
                    let y = ((prefix >> i) & 1) as f64;
                    events
                        .append_outcome(eids[i], 101, 102, published(y))
                        .expect("event");
                    ranges
                        .append_outcome(
                            rids[i],
                            101,
                            102,
                            published(if y == 1.0 { 0.5 } else { 2.0 }),
                        )
                        .expect("range");
                }
                let es = events
                    .assess(ec, 103, OutcomeSelector::FirstPublished)
                    .expect("score");
                let rs = ranges
                    .assess(rc, 103, OutcomeSelector::FirstPublished)
                    .expect("coverage");
                let mut min_score = f64::INFINITY;
                let mut max_score = f64::NEG_INFINITY;
                let mut min_hits = n;
                let mut max_hits = 0;
                for suffix in 0..(1usize << (n - observed)) {
                    let pattern = prefix | (suffix << observed);
                    let hits = pattern.count_ones() as usize;
                    let score = probs
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let error = *p - ((pattern >> i) & 1) as f64;
                            error * error
                        })
                        .sum::<f64>()
                        / n as f64;
                    min_hits = min_hits.min(hits);
                    max_hits = max_hits.max(hits);
                    min_score = min_score.min(score);
                    max_score = max_score.max(score);
                }
                assert_eq!(rs.summary.n_members, n);
                assert_eq!(
                    rs.summary.coverage.expect("coverage").whole_cohort,
                    (
                        Qty::new(min_hits as f64 / n as f64),
                        Qty::new(max_hits as f64 / n as f64),
                    )
                );
                let b = es.summary.brier.expect("Brier").whole_cohort;
                assert!(
                    (b.lower.value() - min_score).abs() < 1e-12,
                    "n={n}, prefix={prefix}"
                );
                assert!(
                    (b.upper.expect("bounded").value() - max_score).abs() < 1e-12,
                    "n={n}, prefix={prefix}"
                );
            }
        }
    }

    #[test]
    fn interval_bounds_use_registered_domain_and_crps_never_invents_an_upper_bound() {
        let policy = AssessmentPolicy {
            outcome_bounds: Some((Qty::new(0.0), Qty::new(3.0))),
            ..AssessmentPolicy::default()
        };
        let p = ForecastPayload::Interval {
            lo: Qty::new(1.0),
            hi: Qty::new(2.0),
            nominal: Some(Qty::new(0.8)),
        };
        let (mut ledger, cohort, ids) = make_cohort(vec![p; 2], policy);
        assert_eq!(
            ledger
                .append_outcome(ids[0], 101, 102, published(4.0))
                .expect_err("physical domain")
                .code,
            "FMINE-REF-109"
        );
        ledger
            .append_outcome(ids[0], 101, 102, published(2.5))
            .expect("score 6");
        let s = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("assessment")
            .summary
            .interval_score
            .expect("score");
        assert_eq!(s.observed_mean, Some(Qty::new(6.0)));
        assert_eq!(
            s.whole_cohort,
            ScoreBounds {
                lower: Qty::new(3.5),
                upper: Some(Qty::new(8.5)),
            }
        );
        let (mut normal, cohort, ids) = make_cohort(
            vec![
                ForecastPayload::Gaussian {
                    mean: Qty::new(0.0),
                    std_dev: Qty::new(1.0),
                };
                2
            ],
            AssessmentPolicy::default(),
        );
        normal
            .append_outcome(ids[0], 101, 102, published(0.0))
            .expect("outcome");
        let s = &normal
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("assessment")
            .summary;
        assert_eq!(s.crps.expect("CRPS").whole_cohort.upper, None);
        assert_eq!(s.interval_score.expect("interval").whole_cohort.upper, None);
        assert_eq!(
            s.crps.expect("CRPS").whole_cohort.lower.value(),
            s.crps
                .expect("CRPS")
                .observed_mean
                .expect("observed")
                .value()
                / 2.0
        );
    }

    #[test]
    fn gaussian_domain_completion_retains_missing_members_and_sealed_assessments() {
        let normal = ForecastPayload::Gaussian {
            mean: Qty::new(0.0),
            std_dev: Qty::new(1.0),
        };
        let (mut ledger, cohort, ids) = make_cohort(
            vec![
                normal.clone(),
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(-2.0), Qty::new(2.0)],
                },
                normal,
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0), Qty::new(2.0)],
                },
            ],
            AssessmentPolicy {
                outcome_bounds: Some((Qty::new(-1.0), Qty::new(2.0))),
                gaussian_crps_bounds: true,
                ..AssessmentPolicy::default()
            },
        );
        for id in &ids[..2] {
            ledger
                .append_outcome(*id, 101, 102, published(0.0))
                .unwrap();
        }
        let original = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .unwrap()
            .clone();
        let summary = &original.summary;
        assert_eq!(
            (summary.n_members, summary.n_resolved, summary.n_unresolved),
            (4, 2, 2)
        );
        assert!(summary.gaussian_crps_bounds);
        let crps = summary.crps.unwrap();
        // Independent standard-normal constants from scoring's known-answer test; empirical
        // CRPS of [-2,2] at zero is 1, and [0,2] has extrema 0.5 and 1.5 over [-1,2].
        let (at_mean, at_two) = (0.233_694_977_255_109_07, 1.452_791_821_685_903);
        for (actual, expected) in [
            (crps.observed_mean.unwrap().value(), (at_mean + 1.0) / 2.0),
            (crps.whole_cohort.lower.value(), (2.0 * at_mean + 1.5) / 4.0),
            (
                crps.whole_cohort.upper.unwrap().value(),
                (at_mean + at_two + 2.5) / 4.0,
            ),
        ] {
            assert!((actual - expected).abs() < 2e-13);
        }
        assert_eq!(summary.flag, CalibrationFlag::Descriptive);
        assert_eq!(summary.mean_standardized_bias, None);
        assert_eq!(&original.canonical_bytes()[8..10], &4u16.to_le_bytes());
        assert!(
            ledger
                .append_outcome(ids[2], 104, 105, published(3.0))
                .is_err()
        );
        assert!(ledger.outcomes(ids[2]).is_empty());
        ledger
            .append_outcome(ids[2], 104, 104, published(2.0))
            .unwrap();
        ledger
            .append_outcome(ids[3], 104, 104, published(-1.0))
            .unwrap();
        let completed = ledger
            .assess(cohort, 105, OutcomeSelector::FirstPublished)
            .unwrap();
        let total = completed.summary.crps.unwrap();
        assert!(
            (total.observed_mean.unwrap().value() - crps.whole_cohort.upper.unwrap().value()).abs()
                < 2e-13
        );
        assert_eq!(total.whole_cohort.lower, total.whole_cohort.upper.unwrap());
        assert_eq!(
            ledger
                .assess(cohort, 103, OutcomeSelector::FirstPublished)
                .unwrap(),
            &original,
            "late resolution must not rewrite the earlier completion bounds or digest"
        );
    }

    #[test]
    fn gaussian_domain_opt_in_is_frozen_and_refusals_do_not_advance_authority() {
        let normal = ForecastPayload::Gaussian {
            mean: Qty::new(0.0),
            std_dev: Qty::new(1.0),
        };
        let policy = AssessmentPolicy {
            outcome_bounds: Some((Qty::new(-1.0), Qty::new(2.0))),
            ..AssessmentPolicy::default()
        };
        let (mut ledger, old, ids) = make_cohort(vec![normal.clone()], policy.clone());
        let (_, bounded_same_name, bounded_ids) = make_cohort(
            vec![normal.clone()],
            AssessmentPolicy {
                gaussian_crps_bounds: true,
                ..policy.clone()
            },
        );
        assert_eq!(ids, bounded_ids);
        assert_ne!(
            old, bounded_same_name,
            "the opt-in is bound even when every other input is identical"
        );
        let mut spec = ledger.cohort(old).unwrap().spec.clone();
        spec.name = "bounded".into();
        spec.policy.gaussian_crps_bounds = true;
        spec.policy.outcome_bounds = None;
        spec.frozen_at_ns = 50;
        assert!(ledger.freeze_cohort(spec.clone()).is_err());
        spec.policy.outcome_bounds = Some((Qty::new(-1.0), Qty::new(2.0)));
        spec.frozen_at_ns = 2;
        let new = ledger.freeze_cohort(spec).unwrap();
        assert_ne!(old, new);
        let mut monitored = ledger.cohort(new).unwrap().spec.clone();
        monitored.name = "bounded and monitored".into();
        monitored.policy.coverage_monitor = Some(CoverageMonitorPolicy {
            alarm_alpha: Qty::new(0.05),
            support: "synthetic independent annual total".into(),
            conditional_null: "Assume P(hit_t | past) = 0.8".into(),
            order: ids.clone(),
        });
        let monitored = ledger.freeze_cohort(monitored).unwrap();
        let with_monitor = ledger
            .assess(monitored, 3, OutcomeSelector::FirstPublished)
            .unwrap();
        assert!(with_monitor.coverage_monitor.is_some());
        assert_eq!(&with_monitor.canonical_bytes()[8..10], &4u16.to_le_bytes());
        let legacy = ledger
            .assess(old, 3, OutcomeSelector::FirstPublished)
            .unwrap()
            .clone();
        let bounded = ledger
            .assess(new, 3, OutcomeSelector::FirstPublished)
            .unwrap();
        assert_eq!(
            legacy.summary.crps.unwrap().whole_cohort,
            ScoreBounds {
                lower: Qty::new(0.0),
                upper: None,
            }
        );
        assert_eq!(&legacy.canonical_bytes()[8..10], &1u16.to_le_bytes());
        assert!(bounded.summary.crps.unwrap().whole_cohort.upper.is_some());
        assert_eq!(ledger.forecast(ids[0]).unwrap().payload, normal);

        for payload in [
            interval(),
            ForecastPayload::Bernoulli {
                probability: Qty::new(0.5),
            },
            ForecastPayload::Empirical {
                samples: vec![Qty::new(0.0), Qty::new(1.0)],
            },
        ] {
            let (mut ledger, old, _) = make_cohort(vec![payload], policy.clone());
            let mut invalid = ledger.cohort(old).unwrap().spec.clone();
            invalid.name = "requires Gaussian".into();
            invalid.frozen_at_ns = 50;
            invalid.policy.gaussian_crps_bounds = true;
            assert!(ledger.freeze_cohort(invalid).is_err());
            ledger
                .register_payload("next", 3, 100, normal.clone())
                .unwrap();
        }

        let (mut ledger, cohort, _) = make_cohort(
            vec![ForecastPayload::Gaussian {
                mean: Qty::new(0.0),
                std_dev: Qty::new(1e-308),
            }],
            AssessmentPolicy {
                outcome_bounds: Some((Qty::new(2.0), Qty::new(3.0))),
                gaussian_crps_bounds: true,
                ..AssessmentPolicy::default()
            },
        );
        let bounded = ledger
            .assess(cohort, 50, OutcomeSelector::FirstPublished)
            .unwrap();
        assert_eq!(
            bounded.summary.crps.unwrap().whole_cohort,
            ScoreBounds {
                lower: Qty::new(2.0),
                upper: Some(Qty::new(3.0)),
            }
        );
        let (mut ledger, cohort, _) = make_cohort(
            vec![ForecastPayload::Gaussian {
                mean: Qty::new(f64::MAX),
                std_dev: Qty::new(1.0),
            }],
            AssessmentPolicy {
                outcome_bounds: Some((Qty::new(-f64::MAX), Qty::new(0.0))),
                gaussian_crps_bounds: true,
                ..AssessmentPolicy::default()
            },
        );
        assert!(
            ledger
                .assess(cohort, 50, OutcomeSelector::FirstPublished)
                .is_err()
        );
        assert!(ledger.assessments.is_empty());
        ledger
            .register_payload("after failed arithmetic", 3, 100, normal)
            .unwrap();
    }

    fn calibrated_case(
        n: usize,
        rho_high: f64,
        residual: impl Fn(usize) -> f64,
    ) -> CalibrationFlag {
        let policy = AssessmentPolicy {
            correlation_range: (Qty::new(0.0), Qty::new(rho_high)),
            ..AssessmentPolicy::default()
        };
        let (mut ledger, cohort, ids) = make_cohort(
            vec![
                ForecastPayload::Gaussian {
                    mean: Qty::new(0.0),
                    std_dev: Qty::new(1.0),
                };
                n
            ],
            policy,
        );
        for (i, id) in ids.iter().enumerate() {
            ledger
                .append_outcome(*id, 101, 102, published(residual(i)))
                .expect("outcome");
        }
        ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("score")
            .summary
            .flag
    }

    #[test]
    fn calibration_needs_frozen_minimum_effective_sample_and_all_outcomes() {
        let nominal = |i: usize| {
            if i.is_multiple_of(5) {
                if i.is_multiple_of(2) { 2.0 } else { -2.0 }
            } else {
                0.0
            }
        };
        assert_eq!(
            calibrated_case(34, 0.0, nominal),
            CalibrationFlag::Descriptive
        );
        assert_eq!(
            calibrated_case(35, 0.0, nominal),
            CalibrationFlag::Calibrated
        );
        assert_eq!(
            calibrated_case(35, 0.5, nominal),
            CalibrationFlag::Descriptive
        );
        assert_eq!(calibrated_case(35, 0.0, |_| 2.0), CalibrationFlag::Biased);
        assert_eq!(
            calibrated_case(35, 0.0, |i| if i.is_multiple_of(2) { 2.0 } else { -2.0 }),
            CalibrationFlag::Overconfident
        );
        let (mut ledger, cohort, ids) = make_cohort(
            vec![interval(); 40],
            AssessmentPolicy {
                correlation_range: (Qty::new(0.0), Qty::new(0.0)),
                ..AssessmentPolicy::default()
            },
        );
        for (i, id) in ids[..35].iter().enumerate() {
            ledger
                .append_outcome(
                    *id,
                    101,
                    102,
                    published(if i.is_multiple_of(5) { 2.0 } else { 0.5 }),
                )
                .expect("outcome");
        }
        assert_eq!(
            ledger
                .assess(cohort, 103, OutcomeSelector::FirstPublished)
                .expect("missing five")
                .summary
                .flag,
            CalibrationFlag::Descriptive
        );
    }

    #[test]
    fn guidance_has_no_fabricated_level_and_quantiles_are_scored_at_declared_levels() {
        let guidance = ForecastPayload::Interval {
            lo: Qty::new(0.0),
            hi: Qty::new(1.0),
            nominal: None,
        };
        let (mut ledger, cohort, ids) = make_cohort(
            vec![guidance; 40],
            AssessmentPolicy {
                correlation_range: (Qty::new(0.0), Qty::new(0.0)),
                ..AssessmentPolicy::default()
            },
        );
        for (i, id) in ids.iter().enumerate() {
            ledger
                .append_outcome(
                    *id,
                    101,
                    102,
                    published(if i.is_multiple_of(5) { 2.0 } else { 0.5 }),
                )
                .expect("guidance outcome");
        }
        let a = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("guidance report");
        assert_eq!(
            a.summary.coverage.expect("hit rate").observed_fraction,
            Some(Qty::new(0.8))
        );
        assert_eq!(a.summary.flag, CalibrationFlag::Descriptive);
        let quantiles = ForecastPayload::Quantiles {
            levels: vec![Qty::new(0.1), Qty::new(0.5), Qty::new(0.9)],
            values: vec![Qty::new(10.0), Qty::new(20.0), Qty::new(30.0)],
        };
        let (mut ledger, cohort, ids) = make_cohort(vec![quantiles], AssessmentPolicy::default());
        ledger
            .append_outcome(ids[0], 101, 102, published(35.0))
            .expect("quantile outcome");
        assert_eq!(
            ledger
                .assess(cohort, 103, OutcomeSelector::FirstPublished)
                .expect("quantile score")
                .summary
                .interval_score
                .expect("score")
                .observed_mean,
            Some(Qty::new(70.0))
        );
    }

    #[test]
    fn legacy_registration_requires_strict_precedence_without_advancing_history() {
        let mut ledger = ForecastLedger::new();
        let existing = ledger
            .register("existing", 10, 100, 3.5, 0.4)
            .expect("existing future forecast");
        let original = ledger.forecast(existing).expect("existing record").clone();

        for registered_ns in [20, 21] {
            let refusal = ledger
                .register("boundary", registered_ns, 20, 3.5, 0.4)
                .expect_err("registration at or after the outcome time must refuse");
            assert_eq!(refusal.code, "FMINE-REF-206");
            assert_eq!(ledger.records.len(), 1);
            assert_eq!(ledger.latest_record_ns, Some(10));
            assert_eq!(ledger.forecast(existing), Some(&original));
            assert!(ledger.outcomes.is_empty());
        }

        // A failed future write must not seal history or prevent a valid earlier registration.
        let id = ledger
            .register("boundary", 19, 20, 3.5, 0.4)
            .expect("one nanosecond before the outcome time is admissible");
        ledger.record_outcome(id, 21, 3.5).expect("later outcome");
        let report = ledger.evaluate_model("boundary").expect("legacy score");
        assert_eq!(
            (report.n_members, report.n_scored, report.n_unresolved),
            (1, 1, 0)
        );
        assert_eq!(report.empirical_coverage_80.value(), 1.0);
        assert_eq!(report.mean_standardized_bias.value(), 0.0);
        assert_eq!(ledger.forecast(existing), Some(&original));
    }

    #[test]
    fn exact_payload_and_policy_are_bound_even_for_legacy_ids() {
        let freeze = |mean: f64, policy: AssessmentPolicy| {
            let mut ledger = ForecastLedger::new();
            let id = ledger
                .register("legacy", 1, 100, mean, 1.0)
                .expect("forecast");
            let digest = ledger
                .freeze_cohort(CohortSpec {
                    name: "same".into(),
                    frozen_at_ns: 2,
                    members: vec![id],
                    resolution_rule: "same".into(),
                    eligible_sources: vec!["synthetic".into()],
                    policy,
                })
                .expect("freeze");
            (id, digest)
        };
        let a = freeze(1.0, AssessmentPolicy::default());
        let b = freeze(1.0 + 1e-10, AssessmentPolicy::default());
        assert_eq!(a.0, b.0, "legacy ID compatibility");
        assert_ne!(a.1, b.1, "full unrounded payload frozen");
        let c = freeze(
            1.0,
            AssessmentPolicy {
                min_calibration_n: 36,
                ..AssessmentPolicy::default()
            },
        );
        assert_ne!(a.1, c.1, "calibration policy frozen");
        let mut ledger = ForecastLedger::new();
        let a = ledger
            .register_payload(
                "new",
                1,
                100,
                ForecastPayload::Gaussian {
                    mean: Qty::new(1.0),
                    std_dev: Qty::new(1.0),
                },
            )
            .expect("new id");
        let b = ledger
            .register_payload(
                "new",
                1,
                100,
                ForecastPayload::Gaussian {
                    mean: Qty::new(1.0 + 1e-10),
                    std_dev: Qty::new(1.0),
                },
            )
            .expect("distinct new id");
        assert_ne!(a, b);
    }

    #[test]
    fn legacy_model_report_cannot_hide_unresolved_members() {
        let mut ledger = ForecastLedger::new();
        let a = ledger.register("m", 1, 100, 0.0, 1.0).expect("forecast");
        ledger
            .register("m", 2, 100, 1000.0, 1.0)
            .expect("unresolved forecast");
        ledger.record_outcome(a, 101, 0.0).expect("outcome");
        let r = ledger.evaluate_model("m").expect("report");
        assert_eq!((r.n_members, r.n_scored, r.n_unresolved), (2, 1, 1));
        assert_eq!(
            r.whole_cohort_coverage_80,
            Some((Qty::new(0.5), Qty::new(1.0)))
        );
        assert_eq!(r.flag, CalibrationFlag::Descriptive);
    }

    #[test]
    fn canonical_cohort_event_and_assessment_golden() {
        // DESIGN: schema golden independently assembled from FOR2/COH1/OUT1/ASM1 frames using the codec and
        // hash primitives, without calling ForecastLedger. The hand-known Brier loss is (1 - 0.25)^2 = 0.5625.
        let mut ledger = ForecastLedger::new();
        let id = ledger
            .register_payload(
                "golden",
                1,
                100,
                ForecastPayload::Bernoulli {
                    probability: Qty::new(0.25),
                },
            )
            .expect("forecast");
        assert_eq!(id.to_string(), "for_e2f937292ccd78013f38f746550e29a5");
        let cohort = ledger
            .freeze_cohort(CohortSpec {
                name: "golden".into(),
                frozen_at_ns: 2,
                members: vec![id],
                resolution_rule: "binary event".into(),
                eligible_sources: vec!["synthetic".into()],
                policy: AssessmentPolicy {
                    correlation_range: (Qty::new(0.0), Qty::new(0.0)),
                    ..AssessmentPolicy::default()
                },
            })
            .expect("cohort");
        assert_eq!(
            cohort.to_hex(),
            "9aabc96a1dd23f0ee2e95c0f02924b21cab9eeb5e9fa647d01cad06ce98107d2"
        );
        ledger
            .append_outcome(
                id,
                101,
                102,
                OutcomeKind::Published {
                    value: Qty::new(1.0),
                    citation: OutcomeCitation {
                        source: "synthetic".into(),
                        vintage: "v1".into(),
                        locator: "synthetic:event".into(),
                        sha256: [7; 32],
                    },
                },
            )
            .expect("outcome");
        assert_eq!(
            ledger.outcomes(id)[0].digest.to_hex(),
            "08098a5c7f6f1b1be8342cc82168b45671489f123a55a16d0b3e5698e4c252df"
        );
        let a = ledger
            .assess(cohort, 103, OutcomeSelector::FirstPublished)
            .expect("assessment");
        assert_eq!(
            a.summary.brier.expect("Brier").observed_mean,
            Some(Qty::new(0.5625))
        );
        assert_eq!(
            a.digest.to_hex(),
            "7d8c61e468bab0d43ed0cbe695da8dc63a0c11a94a1fed2d5628d9229ede0af9"
        );
    }

    #[test]
    fn a_cohort_cannot_omit_an_observed_miss_and_backdate_its_freeze() {
        let mut ledger = ForecastLedger::new();
        let a = ledger.register_payload("a", 1, 100, interval()).expect("a");
        let b = ledger.register_payload("b", 1, 100, interval()).expect("b");
        ledger
            .append_outcome(a, 101, 102, published(100.0))
            .expect("observed miss");
        let selected = CohortSpec {
            name: "selected after the miss".into(),
            frozen_at_ns: 2,
            members: vec![b],
            resolution_rule: "synthetic".into(),
            eligible_sources: vec!["synthetic".into()],
            policy: AssessmentPolicy::default(),
        };
        assert_eq!(
            ledger
                .freeze_cohort(selected)
                .expect_err("omitted member does not erase history")
                .code,
            "FMINE-REF-206"
        );
        assert_eq!(
            ledger
                .register_payload("retrofitted", 1, 100, interval())
                .expect_err("backdated payload")
                .code,
            "FMINE-REF-206"
        );
        assert_eq!(
            ledger
                .register("retrofitted legacy", 1, 100, 100.0, 1.0)
                .expect_err("backdated legacy")
                .code,
            "FMINE-REF-206"
        );
        assert!(ledger.cohorts.is_empty());
        assert_eq!(ledger.records.len(), 2);

        // The next genuinely future forecast is still admitted; no repair of history is needed.
        let c = ledger
            .register_payload("next period", 103, 200, interval())
            .expect("future forecast");
        ledger
            .freeze_cohort(CohortSpec {
                name: "next period".into(),
                frozen_at_ns: 104,
                members: vec![c],
                resolution_rule: "synthetic".into(),
                eligible_sources: vec!["synthetic".into()],
                policy: AssessmentPolicy::default(),
            })
            .expect("future cohort");
    }

    #[test]
    fn an_assessed_cut_seals_the_whole_ledger_and_historical_queries_do_not_reopen_it() {
        let mut ledger = ForecastLedger::new();
        let a = ledger.register_payload("a", 1, 100, interval()).expect("a");
        let b = ledger.register_payload("b", 1, 100, interval()).expect("b");
        let cohort = ledger
            .freeze_cohort(CohortSpec {
                name: "first cohort".into(),
                frozen_at_ns: 2,
                members: vec![a],
                resolution_rule: "synthetic".into(),
                eligible_sources: vec!["synthetic".into()],
                policy: AssessmentPolicy::default(),
            })
            .expect("cohort");
        let original = ledger
            .assess(cohort, 200, OutcomeSelector::FirstPublished)
            .expect("seal")
            .clone();
        ledger
            .assess(cohort, 150, OutcomeSelector::LatestAsOf)
            .expect("historical report");

        // B was not in the assessed cohort: its timestamps must still respect the authority's closed cut.
        assert_eq!(
            ledger
                .append_outcome(b, 151, 152, published(0.5))
                .expect_err("unseen member backdate")
                .code,
            "FMINE-REF-206"
        );
        assert_eq!(
            ledger
                .register_payload("backdated", 199, 300, interval())
                .expect_err("closed registration cut")
                .code,
            "FMINE-REF-206"
        );
        assert_eq!(
            ledger
                .freeze_cohort(CohortSpec {
                    name: "backdated cohort".into(),
                    frozen_at_ns: 3,
                    members: vec![b],
                    resolution_rule: "synthetic".into(),
                    eligible_sources: vec!["synthetic".into()],
                    policy: AssessmentPolicy::default(),
                })
                .expect_err("closed membership cut")
                .code,
            "FMINE-REF-206"
        );
        ledger
            .append_outcome(b, 151, 201, published(0.5))
            .expect("late arrival with honest record time");
        assert_eq!(
            ledger
                .assess(cohort, 200, OutcomeSelector::FirstPublished)
                .expect("unchanged report"),
            &original
        );
        assert_eq!(ledger.outcomes(b).len(), 1);
    }

    #[test]
    fn record_time_is_monotone_across_forecasts_but_equal_time_batches_are_allowed() {
        let mut ledger = ForecastLedger::new();
        let a = ledger.register_payload("a", 1, 100, interval()).expect("a");
        let b = ledger.register_payload("b", 1, 100, interval()).expect("b");
        ledger
            .append_outcome(a, 101, 200, published(0.5))
            .expect("first member");
        assert_eq!(
            ledger
                .append_outcome(b, 101, 199, published(0.5))
                .expect_err("cross-forecast regression")
                .code,
            "FMINE-REF-206"
        );
        ledger
            .append_outcome(b, 101, 200, published(0.5))
            .expect("same record-time batch");
        assert_eq!(ledger.outcomes(a).len(), 1);
        assert_eq!(ledger.outcomes(b).len(), 1);
    }

    #[test]
    fn refused_writes_do_not_advance_the_shared_record_watermark() {
        let (mut ledger, _, ids) = make_cohort(vec![interval()], AssessmentPolicy::default());
        let mut wrong = citation("v1");
        wrong.source = "ineligible".into();
        assert_eq!(
            ledger
                .append_outcome(
                    ids[0],
                    101,
                    1000,
                    OutcomeKind::Published {
                        value: Qty::new(0.5),
                        citation: wrong,
                    }
                )
                .expect_err("source refused")
                .code,
            "FMINE-REF-201"
        );
        ledger
            .append_outcome(ids[0], 101, 102, published(0.5))
            .expect("failed source did not move time");
        assert!(
            ledger
                .register_payload(
                    "invalid",
                    2000,
                    3000,
                    ForecastPayload::Gaussian {
                        mean: Qty::new(f64::NAN),
                        std_dev: Qty::new(1.0),
                    }
                )
                .is_err()
        );
        let next = ledger
            .register_payload("next", 103, 200, interval())
            .expect("failed payload did not move time");
        let mut spec = CohortSpec {
            name: "next".into(),
            frozen_at_ns: 9999,
            members: vec![next],
            resolution_rule: "synthetic".into(),
            eligible_sources: vec!["synthetic".into()],
            policy: AssessmentPolicy::default(),
        };
        assert_eq!(
            ledger
                .freeze_cohort(spec.clone())
                .expect_err("late freeze")
                .code,
            "FMINE-REF-206"
        );
        spec.frozen_at_ns = 104;
        ledger
            .freeze_cohort(spec)
            .expect("failed cohort did not move time or reserve the name");
    }

    #[test]
    fn empirical_and_gaussian_crps_keep_the_whole_frozen_population() {
        let (mut ledger, cohort, ids) = make_cohort(
            vec![
                ForecastPayload::Gaussian {
                    mean: Qty::new(0.0),
                    std_dev: Qty::new(1.0),
                },
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(-2.0), Qty::new(2.0)],
                },
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0), Qty::new(2.0)],
                },
            ],
            AssessmentPolicy {
                outcome_bounds: Some((Qty::new(-3.0), Qty::new(3.0))),
                ..AssessmentPolicy::default()
            },
        );
        for id in &ids[..2] {
            ledger
                .append_outcome(*id, 101, 101, published(0.0))
                .unwrap();
        }
        let assessment = ledger
            .assess(cohort, 102, OutcomeSelector::FirstPublished)
            .unwrap();
        let summary = &assessment.summary;
        let crps = summary.crps.expect("both distribution types have CRPS");
        let gaussian = gaussian_crps(0.0, 1.0, 0.0).unwrap().value();
        for (actual, expected) in [
            (crps.observed_mean.unwrap().value(), (gaussian + 1.0) / 2.0),
            (
                crps.whole_cohort.lower.value(),
                (gaussian + 1.0 + 0.5) / 3.0,
            ),
            (
                crps.whole_cohort.upper.unwrap().value(),
                (gaussian + 1.0 + 3.5) / 3.0,
            ),
        ] {
            assert!((actual - expected).abs() < 1e-14);
        }
        assert_eq!(crps.n_scored, 2);
        assert_eq!(
            (summary.n_members, summary.n_resolved, summary.n_unresolved),
            (3, 2, 1)
        );
        assert_eq!(
            summary.coverage.unwrap().whole_cohort,
            (Qty::new(2.0 / 3.0), Qty::new(1.0))
        );
        assert_eq!(summary.mean_standardized_bias, None);
        assert_eq!(summary.flag, CalibrationFlag::Descriptive);

        let (mut ledger, cohort, _) = make_cohort(
            vec![
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0), Qty::new(2.0)],
                },
                interval(),
            ],
            AssessmentPolicy::default(),
        );
        assert!(
            ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .unwrap()
                .summary
                .crps
                .is_none(),
            "an interval-only member must not disappear from a partial CRPS mean"
        );
    }

    #[test]
    fn empirical_draw_order_is_frozen_while_distribution_scores_are_order_invariant() {
        let samples = [
            vec![Qty::new(4.0), Qty::new(-2.0), Qty::new(1.0)],
            vec![Qty::new(-2.0), Qty::new(1.0), Qty::new(4.0)],
        ];
        let mut ids = Vec::new();
        let mut summaries = Vec::new();
        let mut digests = Vec::new();
        for samples in samples {
            let payload = ForecastPayload::Empirical { samples };
            let (mut ledger, cohort, members) =
                make_cohort(vec![payload.clone()], AssessmentPolicy::default());
            let id = members[0];
            assert_eq!(ledger.forecast(id).unwrap().payload, payload);
            ledger.append_outcome(id, 101, 101, published(2.0)).unwrap();
            let report = ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .unwrap();
            ids.push(id);
            summaries.push(report.summary.clone());
            digests.push(report.digest);
        }
        assert_ne!(
            ids[0], ids[1],
            "supplied order participates in the frozen identity"
        );
        assert_ne!(digests[0], digests[1]);
        assert_eq!(summaries[0], summaries[1]);
    }

    #[test]
    fn invalid_empirical_inputs_and_unrepresentable_scores_do_not_seal_authority_time() {
        let mut ledger = ForecastLedger::new();
        for samples in [
            vec![],
            vec![Qty::new(f64::NAN)],
            vec![Qty::new(f64::INFINITY)],
            vec![Qty::new(0.0); MAX_EMPIRICAL_SAMPLES + 1],
        ] {
            assert!(
                ledger
                    .register_payload("invalid", 200, 300, ForecastPayload::Empirical { samples })
                    .is_err()
            );
        }
        ledger
            .register_payload(
                "valid",
                1,
                100,
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0); MAX_EMPIRICAL_SAMPLES],
                },
            )
            .unwrap();

        let (mut ledger, cohort, ids) = make_cohort(
            vec![ForecastPayload::Empirical {
                samples: vec![Qty::new(-f64::MAX)],
            }],
            AssessmentPolicy::default(),
        );
        ledger
            .append_outcome(ids[0], 101, 101, published(f64::MAX))
            .unwrap();
        assert!(
            ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .is_err()
        );
        ledger
            .register_payload(
                "after refused assessment",
                102,
                200,
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0)],
                },
            )
            .expect("refused arithmetic neither seals nor advances the assessment cut");
    }

    fn weighted(samples: Vec<f64>, numerators: &[i128], denominator: i128) -> ForecastPayload {
        ForecastPayload::WeightedEmpirical {
            samples: samples.into_iter().map(Qty::new).collect(),
            weights: numerators
                .iter()
                .map(|n| ExactQty::new(*n, denominator).unwrap())
                .collect(),
        }
    }

    #[test]
    fn weighted_crps_and_missing_members_share_the_complete_mixed_population() {
        let (mut ledger, cohort, ids) = make_cohort(
            vec![
                ForecastPayload::Gaussian {
                    mean: Qty::new(0.0),
                    std_dev: Qty::new(1.0),
                },
                weighted(vec![0.0, 4.0], &[1, 3], 4),
                ForecastPayload::Empirical {
                    samples: vec![Qty::new(0.0), Qty::new(2.0)],
                },
                weighted(vec![0.0, 4.0], &[1, 3], 4),
            ],
            AssessmentPolicy {
                outcome_bounds: Some((Qty::new(-2.0), Qty::new(6.0))),
                gaussian_crps_bounds: true,
                ..AssessmentPolicy::default()
            },
        );
        for id in &ids[..2] {
            ledger
                .append_outcome(*id, 101, 101, published(0.0))
                .unwrap();
        }
        let report = ledger
            .assess(cohort, 102, OutcomeSelector::FirstPublished)
            .unwrap();
        let summary = &report.summary;
        let score = summary.crps.unwrap();
        let observed = gaussian_crps(0.0, 1.0, 0.0).unwrap().value() + 2.25;
        assert_eq!(
            (summary.n_members, summary.n_resolved, summary.n_unresolved),
            (4, 2, 2)
        );
        assert_eq!(score.n_scored, 2);
        assert!((score.observed_mean.unwrap().value() - observed / 2.0).abs() < 1e-14);
        assert!((score.whole_cohort.lower.value() - (observed + 0.5 + 0.25) / 4.0).abs() < 1e-14);
        assert!(
            (score.whole_cohort.upper.unwrap().value() - (observed + 4.5 + 4.25) / 4.0).abs()
                < 1e-14
        );
        assert_eq!(summary.flag, CalibrationFlag::Descriptive);
        assert_eq!(summary.mean_standardized_bias, None);

        let (mut ledger, cohort, _) = make_cohort(
            vec![weighted(vec![0.0, 4.0], &[1, 3], 4)],
            AssessmentPolicy::default(),
        );
        let report = ledger
            .assess(cohort, 102, OutcomeSelector::FirstPublished)
            .unwrap();
        assert_eq!(
            report.summary.crps.unwrap().whole_cohort,
            ScoreBounds {
                lower: Qty::new(0.25),
                upper: None,
            }
        );
        assert_eq!(report.summary.flag, CalibrationFlag::Unscored);
        let (mut ledger, cohort, _) = make_cohort(
            vec![weighted(vec![0.0, 4.0], &[1, 3], 4), interval()],
            AssessmentPolicy::default(),
        );
        assert!(
            ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .unwrap()
                .summary
                .crps
                .is_none()
        );
    }

    #[test]
    fn weighted_exact_mass_and_supplied_order_are_frozen_without_rewriting_old_reports() {
        let mut identities = Vec::new();
        let mut summaries = Vec::new();
        for payload in [
            weighted(vec![0.0, 4.0], &[1, 3], 4),
            weighted(vec![4.0, 0.0], &[3, 1], 4),
        ] {
            let (mut ledger, cohort, ids) =
                make_cohort(vec![payload.clone()], AssessmentPolicy::default());
            assert_eq!(ledger.forecast(ids[0]).unwrap().payload, payload);
            ledger
                .append_outcome(ids[0], 101, 101, published(1.0))
                .unwrap();
            let original = ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .unwrap()
                .clone();
            identities.push((ids[0], cohort, original.digest));
            summaries.push(original.summary.clone());
            ledger
                .append_outcome(
                    ids[0],
                    103,
                    103,
                    OutcomeKind::Restated {
                        value: Qty::new(4.0),
                        citation: citation("v2"),
                        supersedes: 1,
                    },
                )
                .unwrap();
            assert_eq!(
                ledger
                    .assess(cohort, 102, OutcomeSelector::FirstPublished)
                    .unwrap(),
                &original
            );
            let revised = ledger
                .assess(cohort, 104, OutcomeSelector::LatestAsOf)
                .unwrap();
            assert_eq!(
                revised.summary.crps.unwrap().observed_mean,
                Some(Qty::new(0.25))
            );
        }
        assert_ne!(identities[0], identities[1]);
        assert_eq!(summaries[0], summaries[1]);
        assert_eq!(
            summaries[0].crps.unwrap().observed_mean,
            Some(Qty::new(1.75))
        );

        let denominator = 100_000_000_000_000_000_000;
        let mut ids = Vec::new();
        for numerators in [
            [denominator / 2, denominator / 2],
            [denominator / 2 - 1, denominator / 2 + 1],
        ] {
            let payload = weighted(vec![0.0, 1.0], &numerators, denominator);
            let ForecastPayload::WeightedEmpirical { weights, .. } = &payload else {
                unreachable!()
            };
            assert_eq!(
                weights.iter().map(|w| w.to_f64()).collect::<Vec<_>>(),
                vec![0.5, 0.5]
            );
            ids.push(
                ForecastLedger::new()
                    .register_payload("same", 1, 100, payload)
                    .unwrap(),
            );
        }
        assert_ne!(
            ids[0], ids[1],
            "exact mass changes cannot disappear in floating-point identity"
        );
    }

    #[test]
    fn weighted_diagnostics_use_exact_central_levels_without_implied_calibration() {
        let payload = weighted(vec![0.0, 1.0, 2.0], &[1, 8, 1], 10);
        assert!(coverage::monitor_interval(&payload, 0.2).is_err());
        let (mut ledger, cohort, ids) =
            make_cohort(vec![payload.clone()], AssessmentPolicy::default());
        ledger
            .append_outcome(ids[0], 101, 101, published(2.0))
            .unwrap();
        let digest = ledger
            .assess(cohort, 102, OutcomeSelector::FirstPublished)
            .unwrap()
            .digest;
        let report = ledger.coverage_diagnostics(digest).unwrap();
        assert_eq!(
            report.members[0].intervals.map(|i| i.bounds),
            [
                Some((Qty::new(1.0), Qty::new(1.0))),
                Some((Qty::new(0.0), Qty::new(1.0))),
                Some((Qty::new(0.0), Qty::new(2.0))),
            ]
        );
        assert_eq!(
            report.levels.map(|l| (l.n_supported, l.inside, l.above)),
            [(1, 0, 1), (1, 0, 1), (1, 1, 0)]
        );
        let diagnostics = ledger.assessment_diagnostics(digest).unwrap();
        assert_eq!(
            diagnostics.members[0].value,
            diagnostics::DiagnosticValue::WeightedEmpiricalRank {
                n_samples: 3,
                masses: Some(diagnostics::WeightedRankMasses {
                    below: ExactQty::new(9, 10).unwrap(),
                    equal: ExactQty::new(1, 10).unwrap(),
                    above: ExactQty::from_integer(0),
                }),
            }
        );
        let quantiles = ledger.quantile_diagnostics(digest).unwrap();
        assert_eq!(quantiles.members[0].distribution, "weighted_empirical");
        assert!(quantiles.members[0].quantiles.is_empty());

        let (mut ledger, cohort, ids) = make_cohort(
            vec![payload; 35],
            AssessmentPolicy {
                correlation_range: (Qty::new(0.0), Qty::new(0.0)),
                ..AssessmentPolicy::default()
            },
        );
        for (i, id) in ids.into_iter().enumerate() {
            ledger
                .append_outcome(id, 101, 101, published(if i < 28 { 1.0 } else { 2.0 }))
                .unwrap();
        }
        let report = ledger
            .assess(cohort, 102, OutcomeSelector::FirstPublished)
            .unwrap();
        assert_eq!(
            report.summary.coverage.unwrap().observed_fraction,
            Some(Qty::new(0.8))
        );
        assert_eq!(report.summary.flag, CalibrationFlag::Descriptive);
    }

    #[test]
    fn weighted_refusals_leave_registration_and_assessment_authority_unchanged() {
        let mut ledger = ForecastLedger::new();
        for payload in [
            weighted(vec![1.0, 2.0], &[1], 1),
            weighted(vec![1.0, 2.0], &[1, 1], 3),
            weighted(vec![1.0, 2.0], &[0, 1], 1),
            weighted(vec![1.0, 2.0], &[-1, 2], 1),
        ] {
            assert!(
                ledger
                    .register_payload("invalid", 200, 300, payload)
                    .is_err()
            );
        }
        ledger
            .register_payload("valid", 1, 100, weighted(vec![0.0], &[1], 1))
            .unwrap();
        let (mut ledger, cohort, ids) = make_cohort(
            vec![weighted(vec![-f64::MAX], &[1], 1)],
            AssessmentPolicy::default(),
        );
        ledger
            .append_outcome(ids[0], 101, 101, published(f64::MAX))
            .unwrap();
        assert!(
            ledger
                .assess(cohort, 102, OutcomeSelector::FirstPublished)
                .is_err()
        );
        ledger
            .register_payload("after failed score", 102, 200, weighted(vec![0.0], &[1], 1))
            .unwrap();
    }

    #[test]
    fn policy_cannot_lower_the_minimum_below_thirty_five_independent_outcomes() {
        let mut ledger = ForecastLedger::new();
        let id = ledger
            .register_payload("m", 1, 100, interval())
            .expect("forecast");
        let mut spec = CohortSpec {
            name: "minimum sample".into(),
            frozen_at_ns: 2,
            members: vec![id],
            resolution_rule: "synthetic".into(),
            eligible_sources: vec!["synthetic".into()],
            policy: AssessmentPolicy::default(),
        };
        for minimum in [0, 1, 5, 34] {
            spec.policy.min_calibration_n = minimum;
            assert_eq!(
                ledger
                    .freeze_cohort(spec.clone())
                    .expect_err("no positive small-n calibration")
                    .code,
                "FMINE-REF-109"
            );
        }
        spec.policy.min_calibration_n = MIN_CALIBRATION_N;
        ledger
            .freeze_cohort(spec)
            .expect("registered minimum at the plan floor");
    }
}
