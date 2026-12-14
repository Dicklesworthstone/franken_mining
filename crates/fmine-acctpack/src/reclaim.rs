//! DESIGN (BD-295, plan §20.8). Recompute stockpile recovery at scheduled reclaim.
//! Determinism: DeterministicPerIsa

use fmine_core::codec::Encoder;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_recon::stockpile::{MetallurgicalStateRequest, evaluate_stockpile_metallurgical_state};
use fmine_time::NS_PER_DAY;
use fmine_units::{ExactQty, Qty};

use super::arithmetic;

pub mod stockpile;

const RECOVERY_SCALE: i128 = 1_000_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ReclaimRecovery {
    /// Exposure days are the age at the bound physical stock close.
    pub metallurgy: MetallurgicalStateRequest,
    /// Scheduled reclaim instant in UTC Unix nanoseconds.
    pub reclaim_at_ns: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReclaimEstimate {
    pub reclaim_at_ns: i64,
    pub card_id: String,
    /// Uncalibrated conditional mean and standard deviation from sulphur-class uncertainty.
    pub expected_fraction: ExactQty,
    pub fraction_sd: ExactQty,
    /// Minimum and maximum over the three recovery classes, rounded outward at the same age.
    pub fraction_range: [ExactQty; 2],
    pub recoverable_kg: ExactQty,
}

impl ReclaimRecovery {
    pub(super) fn encode(&self, enc: &mut Encoder) {
        let state = &self.metallurgy;
        let card = &state.card;
        enc.put_i64(self.reclaim_at_ns);
        enc.put_str(&state.stockpile_id);
        enc.put_str(&card.card_id);
        enc.put_str(&card.ore_type);
        for value in [
            state.stot_pct_mean.value(),
            state.stot_pct_sd.value(),
            state.sulfide_s_pct_mean.value(),
            state.corg_pct_mean.value(),
            state.exposure_days.value(),
            state.oxidation_rate_per_day.value(),
            card.l1_max_stot_pct.value(),
            card.l2_max_stot_pct.value(),
            card.recovery_l1.value(),
            card.recovery_l2.value(),
            card.recovery_l3.value(),
            card.oxidation_penalty_per_unit.value(),
        ] {
            enc.put_u64(value.to_bits());
        }
    }

    pub(super) fn evaluate_at_reclaim(
        &self,
        close_ns: i64,
        contained_kg: ExactQty,
    ) -> Result<ReclaimEstimate, Refusal> {
        if self.reclaim_at_ns < close_ns {
            return Err(Refusal::new(
                RefusalCode::SupportMismatch102,
                "scheduled reclaim precedes the stock close",
            ));
        }
        let mut state = self.metallurgy.clone();
        if !state.exposure_days.value().is_finite()
            || state.exposure_days.value() < 0.0
            || state.sulfide_s_pct_mean.value() > state.stot_pct_mean.value()
            || state.card.ore_type.trim().is_empty()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "invalid close-time exposure, sulphide content or ore type for reclaim recovery",
            ));
        }
        let elapsed_ns = i128::from(self.reclaim_at_ns) - i128::from(close_ns);
        state.exposure_days =
            Qty::new(state.exposure_days.value() + elapsed_ns as f64 / NS_PER_DAY as f64);
        let evaluated =
            evaluate_stockpile_metallurgical_state(&state).map_err(|error| error.to_refusal())?;
        // DESIGN: The valuation admits the card only on its unclipped branch.
        let penalty = state.card.oxidation_penalty_per_unit.value()
            * evaluated.oxidation_exposure_theta.value();
        let min_recovery = state
            .card
            .recovery_l1
            .value()
            .min(state.card.recovery_l2.value())
            .min(state.card.recovery_l3.value());
        if penalty > min_recovery {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "scheduled exposure exceeds the degradation card's recovery domain",
            ));
        }
        let max_recovery = state
            .card
            .recovery_l1
            .value()
            .max(state.card.recovery_l2.value())
            .max(state.card.recovery_l3.value());
        let low = min_recovery - penalty;
        let high = max_recovery - penalty;
        // DESIGN: Identical class recoveries have zero spread and need no weighted sum.
        let (mean, sd) = if low == high {
            (low, 0.0)
        } else {
            (
                evaluated.expected_recovery.value(),
                evaluated.recovery_sd.value(),
            )
        };
        let expected_fraction = quantize_fraction(mean)?;
        if mean > 0.0 && expected_fraction.signum() == 0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "positive modeled recovery falls below the supported fractional resolution",
            ));
        }
        // DESIGN: With each class recovery >= penalty, FastTwoSum recovers the subtraction
        // residual. Preserve a loss smaller than one float step before rounding to grid ticks.
        let low = if (min_recovery - low) - penalty < 0.0 {
            low.next_down()
        } else {
            low
        };
        let high = if (max_recovery - high) - penalty > 0.0 {
            high.next_up()
        } else {
            high
        };
        let fraction_range = enclose_recovery(low, high)?;
        if expected_fraction
            .checked_cmp(fraction_range[0])
            .map_err(arithmetic)?
            .is_lt()
            || expected_fraction
                .checked_cmp(fraction_range[1])
                .map_err(arithmetic)?
                .is_gt()
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "modeled recovery lies outside its class bounds at the supported precision",
            ));
        }
        Ok(ReclaimEstimate {
            reclaim_at_ns: self.reclaim_at_ns,
            card_id: evaluated.card_id,
            expected_fraction,
            fraction_sd: quantize_fraction(sd)?,
            fraction_range,
            recoverable_kg: contained_kg
                .checked_mul(expected_fraction)
                .map_err(arithmetic)?,
        })
    }
}

fn quantize_fraction(value: f64) -> Result<ExactQty, Refusal> {
    ExactQty::new(scaled_fraction(value)?.round() as i128, RECOVERY_SCALE).map_err(arithmetic)
}

fn scaled_fraction(value: f64) -> Result<f64, Refusal> {
    if !(0.0..=1.0).contains(&value) {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "modeled recovery statistic must be a finite unit fraction",
        ));
    }
    Ok(value * RECOVERY_SCALE as f64)
}

fn enclose_recovery(low: f64, high: f64) -> Result<[ExactQty; 2], Refusal> {
    let scale = RECOVERY_SCALE as f64;
    let lower_tick = scaled_fraction(low)?.floor();
    let upper_tick = scaled_fraction(high)?.ceil();
    // DESIGN: A rounded multiplication can land on a grid tick from either side.
    // Fused residuals retain the side of the tick before that rounding.
    let lower = lower_tick as i128 - i128::from(low.mul_add(scale, -lower_tick) < 0.0);
    let upper = upper_tick as i128 + i128::from(high.mul_add(scale, -upper_tick) > 0.0);
    Ok([
        ExactQty::new(lower, RECOVERY_SCALE).map_err(arithmetic)?,
        ExactQty::new(upper, RECOVERY_SCALE).map_err(arithmetic)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_bounds_enclose_values_even_when_scaling_rounds_to_a_tick() {
        let cases = [
            (0.0, [0, 0]),
            (0.600_123_458_5, [600_123_458, 600_123_459]),
            (0.7, [699_999_999, 700_000_000]),
            (0.9, [900_000_000, 900_000_001]),
            (0.749_999_999_8, [749_999_999, 750_000_000]),
            (0.75, [750_000_000, 750_000_000]),
            (0.750_000_000_2, [750_000_000, 750_000_001]),
            (1.0, [RECOVERY_SCALE, RECOVERY_SCALE]),
        ];
        for (fraction, ticks) in cases {
            assert_eq!(
                enclose_recovery(fraction, fraction).unwrap(),
                ticks.map(|tick| ExactQty::new(tick, RECOVERY_SCALE).unwrap())
            );
        }
        assert_eq!(
            quantize_fraction(0.600_123_458_5).unwrap(),
            ExactQty::new(600_123_459, RECOVERY_SCALE).unwrap()
        );
    }
}
