//! Determinism: BitwisePortable
//! DESIGN. Two homogeneous lots, one dated receipt and one reclaim. Keep
//! each extremum paired with its own feasible mass and metal allocation.

use super::{Channel::*, *};
use fmine_numerics::exact_feas::{LinearMaximumError, maximize_nonnegative};

/// DESIGN. Grades are conditional inputs, not inferred from the survey.
/// Positive offset means both dispatch totals read high by the same dry tonnes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoLots {
    pub source: SourceAnchor,
    pub receipt_ns: i64,
    pub reclaim_ns: i64,
    pub opening_g_per_t: ExactQty,
    pub receipt_g_per_t: ExactQty,
    pub cutoff_g_per_t: ExactQty,
    pub max_dispatch_offset_t: ExactQty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    /// Opening lot followed by the new receipt, dry metric tonnes.
    pub retained: [ExactQty; 2],
    pub reclaimed: [ExactQty; 2],
    pub dispatch_offset_t: ExactQty,
    pub closing_t: ExactQty,
    pub contained_g: ExactQty,
    /// Closing contained grams minus cutoff times closing dry tonnes.
    pub margin_g: ExactQty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bounds {
    pub dry_tonnes: [Allocation; 2],
    pub contained_grams: [Allocation; 2],
    pub routing_margin: [Allocation; 2],
}

impl Bounds {
    pub fn separating_observation(&self) -> Option<&'static str> {
        let [lo, hi] = &self.routing_margin;
        (lo.margin_g.signum() < 0 && hi.margin_g.signum() > 0).then_some(
            "Measure closing dry tonnes separately by lot or assay a representative closing blend",
        )
    }
}

const ZERO: ExactQty = ExactQty::from_integer(0);
const ONE: ExactQty = ExactQty::from_integer(1);
const NEG: ExactQty = ExactQty::from_integer(-1);

impl TwoLots {
    pub(super) fn bind(&self, period: ValidTime, enc: &mut Encoder) -> Result<(), ReconError> {
        let shift = period.start_ns..period.end_ns;
        if !anchored(&self.source)
            || !shift.contains(&self.receipt_ns)
            || !shift.contains(&self.reclaim_ns)
            || self.receipt_ns == self.reclaim_ns
        {
            return Err(support(
                "require anchored, distinctly dated receipt and reclaim within the shift",
            ));
        }
        enc.put_i64(self.receipt_ns);
        enc.put_i64(self.reclaim_ns);
        for q in [
            self.opening_g_per_t,
            self.receipt_g_per_t,
            self.cutoff_g_per_t,
            self.max_dispatch_offset_t,
        ] {
            if q.signum() < 0 {
                return Err(ReconError::invalid(
                    "stockpile lots",
                    "negative grade, cutoff or offset bound",
                ));
            }
            enc.put_i128(q.num());
            enc.put_i128(q.den());
        }
        Ok(())
    }

    pub(super) fn solve(
        &self,
        readings: &BTreeMap<Channel, Reading>,
    ) -> Result<Option<Bounds>, ReconError> {
        // DESIGN. Columns are retained A/B, reclaimed A/B, positive and
        // negative parts of ONE dispatch offset. Nonnegativity is intrinsic.
        let mut rows = vec![vec![ZERO, ZERO, ZERO, ZERO, ONE, ONE]];
        let mut rhs = vec![self.max_dispatch_offset_t];
        if self.reclaim_ns < self.receipt_ns {
            rows.push(vec![ZERO, ZERO, ZERO, ONE, ZERO, ZERO]);
            rhs.push(ZERO);
        }
        for (channel, coefficients) in [
            (OpeningSurvey, [1, 0, 1, 0, 0, 0]),
            (ClosingSurvey, [1, 1, 0, 0, 0, 0]),
            (DispatchReceipt, [0, 1, 0, 1, 1, -1]),
            (DispatchReclaim, [0, 0, 1, 1, 1, -1]),
            (BeltReclaim, [0, 0, 1, 1, 0, 0]),
        ] {
            let row = &readings[&channel];
            let mass = row.dry_tonnes()?;
            for sign in [1, -1] {
                rows.push(
                    coefficients
                        .map(|v| ExactQty::from_integer(sign * v))
                        .to_vec(),
                );
                rhs.push(
                    row.dry_error_tonnes
                        .checked_add(
                            mass.checked_mul(ExactQty::from_integer(sign))
                                .map_err(arithmetic)?,
                        )
                        .map_err(arithmetic)?,
                );
            }
        }
        let extrema = |left: ExactQty, right: ExactQty| {
            let endpoint = |sign: ExactQty| {
                let c = [
                    left.checked_mul(sign).map_err(arithmetic)?,
                    right.checked_mul(sign).map_err(arithmetic)?,
                    ZERO,
                    ZERO,
                    ZERO,
                    ZERO,
                ];
                let solution = match maximize_nonnegative(&rows, &rhs, &c) {
                    Ok(solution) => solution,
                    Err(LinearMaximumError::Infeasible) => return Ok(None),
                    Err(LinearMaximumError::Uncertified(reason)) => {
                        return Err(ReconError::NumericalFailure {
                            detail: reason.into(),
                        });
                    }
                };
                let [a, b, x, y, p, n] = solution.variables[..] else {
                    return Err(ReconError::NumericalFailure {
                        detail: "incomplete allocation".into(),
                    });
                };
                let offset = p.checked_sub(n).map_err(arithmetic)?;
                let closing = a.checked_add(b).map_err(arithmetic)?;
                let taken = x.checked_add(y).map_err(arithmetic)?;
                // Replay physical totals independently of the inequality matrix.
                for (channel, predicted) in [
                    (OpeningSurvey, a.checked_add(x)),
                    (ClosingSurvey, Ok(closing)),
                    (
                        DispatchReceipt,
                        b.checked_add(y).and_then(|q| q.checked_add(offset)),
                    ),
                    (DispatchReclaim, taken.checked_add(offset)),
                    (BeltReclaim, Ok(taken)),
                ] {
                    let r = &readings[&channel];
                    let delta = predicted
                        .map_err(arithmetic)?
                        .checked_sub(r.dry_tonnes()?)
                        .map_err(arithmetic)?;
                    if !within(delta, r.dry_error_tonnes)? {
                        return Err(ReconError::NumericalFailure {
                            detail: format!("allocation violates {channel:?}"),
                        });
                    }
                }
                if !within(offset, self.max_dispatch_offset_t)?
                    || (self.reclaim_ns < self.receipt_ns && y != ZERO)
                {
                    return Err(ReconError::NumericalFailure {
                        detail: "allocation violates calibration or chronology".into(),
                    });
                }
                let metal = a
                    .checked_mul(self.opening_g_per_t)
                    .and_then(|v| v.checked_add(b.checked_mul(self.receipt_g_per_t)?))
                    .map_err(arithmetic)?;
                Ok(Some(Allocation {
                    retained: [a, b],
                    reclaimed: [x, y],
                    dispatch_offset_t: offset,
                    closing_t: closing,
                    contained_g: metal,
                    margin_g: metal
                        .checked_sub(
                            closing
                                .checked_mul(self.cutoff_g_per_t)
                                .map_err(arithmetic)?,
                        )
                        .map_err(arithmetic)?,
                }))
            };
            match (endpoint(NEG)?, endpoint(ONE)?) {
                (Some(lo), Some(hi)) => Ok(Some([lo, hi])),
                (None, None) => Ok(None),
                _ => Err(ReconError::NumericalFailure {
                    detail: "inconsistent stockpile feasibility".into(),
                }),
            }
        };
        let Some(dry_tonnes) = extrema(ONE, ONE)? else {
            return Ok(None);
        };
        let certified = |pair: Option<_>| {
            pair.ok_or_else(|| ReconError::NumericalFailure {
                detail: "feasible set changed with objective".into(),
            })
        };
        let contained_grams = certified(extrema(self.opening_g_per_t, self.receipt_g_per_t)?)?;
        let routing_margin = certified(extrema(
            self.opening_g_per_t
                .checked_sub(self.cutoff_g_per_t)
                .map_err(arithmetic)?,
            self.receipt_g_per_t
                .checked_sub(self.cutoff_g_per_t)
                .map_err(arithmetic)?,
        )?)?;
        Ok(Some(Bounds {
            dry_tonnes,
            contained_grams,
            routing_margin,
        }))
    }
}
