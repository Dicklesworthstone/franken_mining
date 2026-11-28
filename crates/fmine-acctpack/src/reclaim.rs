//! DESIGN (BD-295, plan §20.8). Recompute stockpile recovery at scheduled reclaim.
//! Determinism: DeterministicPerIsa

use fmine_core::codec::Encoder;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_recon::stockpile::{MetallurgicalStateRequest, evaluate_stockpile_metallurgical_state};
use fmine_time::NS_PER_DAY;
use fmine_units::ExactQty;

use super::arithmetic;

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
    /// Minimum and maximum over the three recovery classes, at the same scheduled age.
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
            state.stot_pct_mean,
            state.stot_pct_sd,
            state.sulfide_s_pct_mean,
            state.corg_pct_mean,
            state.exposure_days,
            state.oxidation_rate_per_day,
            card.l1_max_stot_pct,
            card.l2_max_stot_pct,
            card.recovery_l1,
            card.recovery_l2,
            card.recovery_l3,
            card.oxidation_penalty_per_unit,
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
        if !state.exposure_days.is_finite()
            || state.exposure_days < 0.0
            || state.sulfide_s_pct_mean > state.stot_pct_mean
            || state.card.ore_type.trim().is_empty()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "invalid close-time exposure, sulphide content or ore type for reclaim recovery",
            ));
        }
        let elapsed_ns = i128::from(self.reclaim_at_ns) - i128::from(close_ns);
        state.exposure_days += elapsed_ns as f64 / NS_PER_DAY as f64;
        let evaluated =
            evaluate_stockpile_metallurgical_state(&state).map_err(|error| error.to_refusal())?;
        // DESIGN: The valuation admits the card only on its unclipped branch.
        let penalty = state.card.oxidation_penalty_per_unit * evaluated.oxidation_exposure_theta;
        let min_recovery = state
            .card
            .recovery_l1
            .min(state.card.recovery_l2)
            .min(state.card.recovery_l3);
        if penalty > min_recovery {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "scheduled exposure exceeds the degradation card's recovery domain",
            ));
        }
        let max_recovery = state
            .card
            .recovery_l1
            .max(state.card.recovery_l2)
            .max(state.card.recovery_l3);
        let low = min_recovery - penalty;
        let high = max_recovery - penalty;
        // DESIGN: Identical class recoveries have zero spread and need no weighted sum.
        let (mean, sd) = if low == high {
            (low, 0.0)
        } else {
            (evaluated.expected_recovery, evaluated.recovery_sd)
        };
        let expected_fraction = quantize_fraction(mean)?;
        if mean > 0.0 && expected_fraction.signum() == 0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "positive modeled recovery falls below the supported fractional resolution",
            ));
        }
        let fraction_range = [quantize_fraction(low)?, quantize_fraction(high)?];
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
    if !(0.0..=1.0).contains(&value) {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "modeled recovery statistic must be a finite unit fraction",
        ));
    }
    const BILLION: i128 = 1_000_000_000;
    ExactQty::new((value * BILLION as f64).round() as i128, BILLION).map_err(arithmetic)
}
