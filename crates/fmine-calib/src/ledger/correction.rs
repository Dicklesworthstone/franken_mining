//! DESIGN (BD-049, plan §10.3): an explicit, unissued Gaussian correction proposal from a saved
//! assessment. Historical fitting never edits a forecast or confers calibration. The complete cohort
//! and exact model/metadata key are required; no favorable subset is selected.
//! Determinism: DeterministicPerIsa (fixed member order, `det` logarithm/exponential, canonical bits).

use fmine_core::{Digest32, Encoder, ObjectId, blake3_hash, det};
use fmine_evidence::Refusal;

use super::{
    ForecastLedger, ForecastMetadata, ForecastPayload, FrozenForecast, MemberAssessment,
    MemberOutcome, OutcomeSelector, absent, domain, floats, late, score_refusal,
};
use crate::{ForecastValue, Probability, Qty, Scalar, ScaleFactor};

mod series;
pub use series::{
    CorrectionSeriesProposal, CorrectionTrainingAssessment, SERIES_METHOD, SERIES_NO_CLAIM,
};

pub const METHOD: &str = "pooled-log-bias-gaussian-inflation-v1";
pub const NO_CLAIM: &str = "Unissued correction proposal fitted on one complete saved assessment, not a registered forecast, hierarchical fit or calibration result. The same model and full declared segment are required. All selected historical outcomes remain visible. Fitted coverage reuses training outcomes and is not out-of-sample evidence. No original forecast, outcome, assessment or journal record is changed; separate prospective registration and later scoring are required.";
pub const ADDITIVE_METHOD: &str = "pooled-additive-residual-gaussian-inflation-v1";
pub const ADDITIVE_NO_CLAIM: &str = "Unissued additive correction proposal fitted on one complete saved assessment, not a registered forecast, hierarchical fit or calibration result. Residuals and the mean shift retain the target's declared unit; predictive standard deviations are inflated without rescaling or narrowing. Signed and zero observations remain in the complete declared segment. Fitted coverage reuses training outcomes and is not out-of-sample evidence. No original forecast, outcome, assessment or journal record is changed; separate prospective registration and later scoring are required.";

/// The selected error model is explicit; a failed log-domain admission never falls back to additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectionMethod {
    MultiplicativeLog,
    AdditiveResidual,
}

impl CorrectionMethod {
    #[must_use]
    pub const fn single_name(self) -> &'static str {
        match self {
            Self::MultiplicativeLog => METHOD,
            Self::AdditiveResidual => ADDITIVE_METHOD,
        }
    }

    #[must_use]
    pub const fn series_name(self) -> &'static str {
        match self {
            Self::MultiplicativeLog => SERIES_METHOD,
            Self::AdditiveResidual => series::ADDITIVE_SERIES_METHOD,
        }
    }

    #[must_use]
    pub const fn no_claim(self) -> &'static str {
        match self {
            Self::MultiplicativeLog => NO_CLAIM,
            Self::AdditiveResidual => ADDITIVE_NO_CLAIM,
        }
    }

    #[must_use]
    pub const fn series_no_claim(self) -> &'static str {
        match self {
            Self::MultiplicativeLog => SERIES_NO_CLAIM,
            Self::AdditiveResidual => series::ADDITIVE_SERIES_NO_CLAIM,
        }
    }

    const fn encoding_version(self) -> u16 {
        match self {
            Self::MultiplicativeLog => 1,
            Self::AdditiveResidual => 2,
        }
    }

    fn value(self, value: f64) -> Result<f64, Refusal> {
        match self {
            Self::MultiplicativeLog => positive(value),
            Self::AdditiveResidual => numeric(value),
        }
    }
}

/// One unchanged forecast and the particular outcome already selected by the immutable assessment.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionMember {
    pub raw: FrozenForecast,
    pub selected: MemberAssessment,
    /// Log(actual / raw mean), or actual - raw mean in the target's unit, under the declared method.
    pub error: Qty<Scalar>,
    pub corrected_interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    pub raw_inside: bool,
    pub corrected_inside: bool,
}

/// A dimensioned predictive distribution stays attached to its complete frozen target and source cohort.
/// Log corrections expose a dimensionless factor; additive corrections expose a shift in the target unit.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionProposal {
    pub method: CorrectionMethod,
    pub assessment_digest: Digest32,
    pub cohort_digest: Digest32,
    pub training_as_of_ns: i64,
    pub selector: OutcomeSelector,
    pub alpha: Qty<Probability>,
    pub metadata: ForecastMetadata,
    pub members: Vec<CorrectionMember>,
    pub mean_error: Qty<Scalar>,
    pub sample_error_std_dev: Qty<Scalar>,
    /// Multiplicative factor or additive shift, according to `method`.
    pub adjustment: Qty<Scalar>,
    pub inflation: Qty<ScaleFactor>,
    pub required_training_hits: usize,
    pub raw_training_hits: usize,
    pub corrected_training_hits: usize,
    pub raw: FrozenForecast,
    pub raw_interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    pub corrected: ForecastPayload,
    pub corrected_interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    pub digest: Digest32,
}

struct FittedCorrection {
    members: Vec<CorrectionMember>,
    mean_error: Qty<Scalar>,
    sample_error_std_dev: Qty<Scalar>,
    adjustment: Qty<Scalar>,
    inflation: Qty<ScaleFactor>,
    required_training_hits: usize,
    raw_training_hits: usize,
    corrected_training_hits: usize,
    raw_interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    corrected: ForecastPayload,
    corrected_interval: (Qty<ForecastValue>, Qty<ForecastValue>),
}

fn numeric(value: f64) -> Result<f64, Refusal> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(domain("correction arithmetic is not representable"))
    }
}

fn positive(value: f64) -> Result<f64, Refusal> {
    let value = numeric(value)?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(domain(
            "multiplicative correction requires strictly positive representable quantities",
        ))
    }
}

fn gaussian(payload: &ForecastPayload, method: CorrectionMethod) -> Result<(f64, f64), Refusal> {
    let ForecastPayload::Gaussian { mean, std_dev } = payload else {
        return Err(domain(
            "correction requires Gaussian forecasts throughout the complete cohort",
        ));
    };
    Ok((method.value(mean.value())?, positive(std_dev.value())?))
}

fn interval(payload: &ForecastPayload, alpha: f64) -> Result<(f64, f64), Refusal> {
    let bounds = payload
        .interval(alpha)
        .map_err(score_refusal)?
        .ok_or_else(|| domain("correction requires a continuous predictive interval"))?;
    if bounds.0 >= bounds.1 {
        return Err(domain(
            "correction Gaussian interval is not representable at its nonzero spread",
        ));
    }
    Ok(bounds)
}

fn corrected(
    raw: &ForecastPayload,
    adjustment: f64,
    inflation: f64,
    method: CorrectionMethod,
) -> Result<ForecastPayload, Refusal> {
    let (mean, std_dev) = gaussian(raw, method)?;
    let result = match method {
        CorrectionMethod::MultiplicativeLog => ForecastPayload::Gaussian {
            mean: Qty::new(positive(mean * adjustment)?),
            std_dev: Qty::new(positive(positive(std_dev * adjustment)? * inflation)?),
        },
        CorrectionMethod::AdditiveResidual => ForecastPayload::Gaussian {
            mean: Qty::new(numeric(mean + adjustment)?),
            std_dev: Qty::new(positive(std_dev * inflation)?),
        },
    };
    result.validate()?;
    Ok(result)
}

fn inside(bounds: (f64, f64), value: f64) -> bool {
    bounds.0 <= value && value <= bounds.1
}

impl ForecastLedger {
    /// Fit an explicitly uncalibrated correction to an already saved complete assessment and show its
    /// effect on a later, unresolved raw forecast. Does not select outcomes again or advance any clock.
    /// The saved cohort's alpha is the sole fitted level; incompatible target-cohort levels refuse.
    pub fn correction_proposal(
        &self,
        assessment_digest: Digest32,
        raw_forecast_id: ObjectId,
    ) -> Result<CorrectionProposal, Refusal> {
        self.correction_proposal_with_method(
            assessment_digest,
            raw_forecast_id,
            CorrectionMethod::MultiplicativeLog,
        )
    }

    /// Fit the explicitly selected error model. Additive residuals admit signed and zero quantities
    /// without changing cohort membership, source selection or the prospective target boundary.
    pub fn correction_proposal_with_method(
        &self,
        assessment_digest: Digest32,
        raw_forecast_id: ObjectId,
        method: CorrectionMethod,
    ) -> Result<CorrectionProposal, Refusal> {
        let assessment = self
            .assessments
            .values()
            .find(|report| report.digest == assessment_digest)
            .ok_or_else(|| absent("correction requires an existing immutable assessment"))?;
        let cohort = self
            .cohorts
            .get(&assessment.cohort)
            .ok_or_else(|| absent("correction training cohort is unavailable"))?;
        let raw = self
            .records
            .get(&raw_forecast_id)
            .ok_or_else(|| absent("correction target forecast is not registered"))?;
        if raw.registered_ns <= assessment.as_of_ns || raw.freeze_time_ns <= raw.registered_ns {
            return Err(late(
                "correction target must have been registered strictly after the saved training cut and before its outcome",
            ));
        }
        if self
            .outcomes
            .get(&raw_forecast_id)
            .is_some_and(|events| !events.is_empty())
        {
            return Err(late(
                "a correction proposal cannot target a forecast with any recorded outcome event",
            ));
        }
        let metadata = raw
            .metadata
            .as_ref()
            .ok_or_else(|| domain("correction requires prospectively declared target metadata"))?;
        gaussian(&raw.payload, method)?;
        let alpha = cohort.spec.policy.alpha;
        if self.cohorts.values().any(|target| {
            target.spec.members.contains(&raw_forecast_id)
                && target.spec.policy.alpha.value().to_bits() != alpha.value().to_bits()
        }) {
            return Err(domain(
                "correction target cohorts must use the training assessment's exact alpha",
            ));
        }
        let n = assessment.per_member.len();
        if n < 2 || assessment.summary.n_unresolved != 0 {
            return Err(domain(
                "correction needs at least two resolved members and no unresolved member in the complete frozen cohort",
            ));
        }
        let fit =
            self.fit_correction(raw, metadata, alpha.value(), &assessment.per_member, method)?;
        let mut report = CorrectionProposal {
            method,
            assessment_digest,
            cohort_digest: cohort.digest,
            training_as_of_ns: assessment.as_of_ns,
            selector: assessment.selector,
            alpha,
            metadata: metadata.clone(),
            members: fit.members,
            mean_error: fit.mean_error,
            sample_error_std_dev: fit.sample_error_std_dev,
            adjustment: fit.adjustment,
            inflation: fit.inflation,
            required_training_hits: fit.required_training_hits,
            raw_training_hits: fit.raw_training_hits,
            corrected_training_hits: fit.corrected_training_hits,
            raw: raw.clone(),
            raw_interval: fit.raw_interval,
            corrected: fit.corrected,
            corrected_interval: fit.corrected_interval,
            digest: Digest32([0; 32]),
        };
        report.digest = digest(&report);
        Ok(report)
    }

    // Both proposal paths fit the same complete population in its declared canonical order. Keeping
    // the arithmetic here preserves the original single-assessment calculation and COR1 bytes.
    fn fit_correction(
        &self,
        raw: &FrozenForecast,
        metadata: &ForecastMetadata,
        alpha: f64,
        selected_members: &[MemberAssessment],
        method: CorrectionMethod,
    ) -> Result<FittedCorrection, Refusal> {
        let n = selected_members.len();
        if n < 2 {
            return Err(domain(
                "correction needs at least two resolved training members",
            ));
        }
        let mut members = Vec::with_capacity(n);
        let mut mean_error = 0.0;
        for selected in selected_members {
            let forecast = self
                .records
                .get(&selected.forecast_id)
                .ok_or_else(|| absent("correction training forecast is unavailable"))?;
            if forecast.model_key != raw.model_key || forecast.metadata.as_ref() != Some(metadata) {
                return Err(domain(
                    "correction requires the same model, family, author, domain, horizon, site, quantity and unit for every training member and target",
                ));
            }
            if forecast.freeze_time_ns >= raw.registered_ns {
                return Err(late(
                    "correction training outcome boundaries must precede target registration",
                ));
            }
            let (mean, _) = gaussian(&forecast.payload, method)?;
            let MemberOutcome::Resolved { value, .. } = &selected.outcome else {
                return Err(domain(
                    "an unresolved member cannot be excluded from correction fitting",
                ));
            };
            let value = method.value(value.value())?;
            let error = match method {
                // DESIGN: logarithm subtraction avoids overflowing a representable pair's ratio.
                CorrectionMethod::MultiplicativeLog => numeric(det::ln(value) - det::ln(mean))?,
                CorrectionMethod::AdditiveResidual => numeric(value - mean)?,
            };
            mean_error = numeric(mean_error + error / n as f64)?;
            members.push(CorrectionMember {
                raw: forecast.clone(),
                selected: selected.clone(),
                error: Qty::new(error),
                corrected_interval: (Qty::new(0.0), Qty::new(0.0)),
                raw_inside: inside(interval(&forecast.payload, alpha)?, value),
                corrected_inside: false,
            });
        }
        let sample_error_variance = members.iter().try_fold(0.0, |sum, member| {
            let residual = member.error.value() - mean_error;
            numeric(sum + residual * residual / (n - 1) as f64)
        })?;
        let sample_error_std_dev = numeric(sample_error_variance.sqrt())?;
        let adjustment = match method {
            CorrectionMethod::MultiplicativeLog => positive(det::exp(mean_error))?,
            CorrectionMethod::AdditiveResidual => mean_error,
        };
        let unit_gaussian = ForecastPayload::Gaussian {
            mean: Qty::new(0.0),
            std_dev: Qty::new(1.0),
        };
        let z = positive(interval(&unit_gaussian, alpha)?.1)?;
        let mut required_inflations = Vec::with_capacity(n);
        for member in &members {
            let (mean, std_dev) = gaussian(&member.raw.payload, method)?;
            let MemberOutcome::Resolved { value, .. } = member.selected.outcome else {
                return Err(domain("correction member unexpectedly unresolved"));
            };
            let (center, radius) = match method {
                CorrectionMethod::MultiplicativeLog => (
                    positive(mean * adjustment)?,
                    positive(positive(std_dev * adjustment)? * z)?,
                ),
                CorrectionMethod::AdditiveResidual => {
                    (numeric(mean + adjustment)?, positive(std_dev * z)?)
                }
            };
            required_inflations.push(numeric((value.value() - center).abs() / radius)?);
        }
        required_inflations.sort_by(f64::total_cmp);
        // DESIGN: inverse empirical CDF at 1-alpha, with one complete training denominator. The
        // explicit floor forbids narrowing after bias rescaling; a factor below one can still reduce
        // absolute raw width. Upward rounding protects the selected endpoint.
        let required_training_hits = ((1.0 - alpha) * n as f64).ceil() as usize;
        let quantile = *required_inflations
            .get(required_training_hits.saturating_sub(1))
            .ok_or_else(|| domain("correction empirical coverage rank is invalid"))?;
        let inflation = if quantile > 1.0 {
            positive(quantile.next_up())?
        } else {
            1.0
        };
        for member in &mut members {
            let ci = interval(
                &corrected(&member.raw.payload, adjustment, inflation, method)?,
                alpha,
            )?;
            member.corrected_interval = (Qty::new(ci.0), Qty::new(ci.1));
            let MemberOutcome::Resolved { value, .. } = member.selected.outcome else {
                return Err(domain("correction member unexpectedly unresolved"));
            };
            member.corrected_inside = inside(ci, value.value());
        }
        let raw_training_hits = members.iter().filter(|member| member.raw_inside).count();
        let corrected_training_hits = members
            .iter()
            .filter(|member| member.corrected_inside)
            .count();
        if corrected_training_hits < required_training_hits {
            return Err(domain(
                "floating-point interval endpoints cannot certify the fitted training coverage; no rounded success is emitted",
            ));
        }
        let corrected = corrected(&raw.payload, adjustment, inflation, method)?;
        let raw_interval = interval(&raw.payload, alpha)?;
        let corrected_interval = interval(&corrected, alpha)?;
        Ok(FittedCorrection {
            members,
            mean_error: Qty::new(mean_error),
            sample_error_std_dev: Qty::new(sample_error_std_dev),
            adjustment: Qty::new(adjustment),
            inflation: Qty::new(inflation),
            required_training_hits,
            raw_training_hits,
            corrected_training_hits,
            raw_interval: (Qty::new(raw_interval.0), Qty::new(raw_interval.1)),
            corrected_interval: (
                Qty::new(corrected_interval.0),
                Qty::new(corrected_interval.1),
            ),
            corrected,
        })
    }
}

fn digest(report: &CorrectionProposal) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"COR1", report.method.encoding_version());
    enc.put_str(report.method.single_name());
    enc.put_str(report.method.no_claim());
    enc.put_fixed(&report.assessment_digest.0);
    enc.put_fixed(&report.cohort_digest.0);
    enc.put_i64(report.training_as_of_ns);
    enc.put_u8(match report.selector {
        OutcomeSelector::FirstPublished => 0,
        OutcomeSelector::LatestAsOf => 1,
    });
    report.metadata.encode(&mut enc);
    report.raw.encode(&mut enc);
    report.corrected.encode(&mut enc);
    floats(
        &mut enc,
        &[
            report.alpha.value(),
            report.mean_error.value(),
            report.sample_error_std_dev.value(),
            report.adjustment.value(),
            report.inflation.value(),
            report.raw_interval.0.value(),
            report.raw_interval.1.value(),
            report.corrected_interval.0.value(),
            report.corrected_interval.1.value(),
        ],
    );
    for count in [
        report.required_training_hits,
        report.raw_training_hits,
        report.corrected_training_hits,
        report.members.len(),
    ] {
        enc.put_u64(count as u64);
    }
    for member in &report.members {
        member.raw.encode(&mut enc);
        floats(
            &mut enc,
            &[
                member.error.value(),
                member.corrected_interval.0.value(),
                member.corrected_interval.1.value(),
            ],
        );
        enc.put_u8(u8::from(member.raw_inside));
        enc.put_u8(u8::from(member.corrected_inside));
        member.selected.encode(&mut enc);
    }
    blake3_hash(&enc.finish())
}

#[cfg(test)]
mod tests;
