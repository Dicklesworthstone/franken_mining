//! DESIGN (bd-7ehc). Historical scheduling of extra stock reviews at UTC quarter starts.
//! Determinism: Exact

use super::{Mass, carry::RollForward, mismatch};
use crate::{ZERO, arithmetic};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_time::{CivilDate, NS_PER_DAY, days_in_month};
use fmine_units::ExactQty;

pub(super) struct Close {
    pub period: String,
    pub start_ns: i64,
    pub end_ns: i64,
    pub review_ns: i64,
    pub opening: ExactQty,
    pub issued: ExactQty,
    pub closing: ExactQty,
    pub count_minus_replay: Mass,
    pub changed_weight: Option<String>,
}

pub struct Decision<'a> {
    pub period: &'a str,
    pub review_ns: i64,
    pub known_delta_usd: ExactQty,
    pub flag: bool,
    /// Last dry-weight revision in the admitted history. A starting point for inspection only.
    pub check_lot: Option<&'a str>,
}

pub struct Outcome<'a> {
    pub first_period: &'a str,
    pub last_period: &'a str,
    pub available_ns: i64,
    pub opening_delta_usd: ExactQty,
    pub issued_delta_usd: ExactQty,
    pub closing_delta_usd: ExactQty,
    pub count_minus_replay: Mass,
    /// A partial quarter cannot establish its quarter-end result.
    pub reached_threshold: Option<bool>,
}

pub struct Quarter<'a> {
    pub label: String,
    pub start_ns: i64,
    pub decision: Option<Decision<'a>>,
    pub months: usize,
    pub outcome: Option<Outcome<'a>>,
}

fn reaches(delta: ExactQty, threshold: ExactQty) -> Result<bool, Refusal> {
    let size = if delta.signum() < 0 {
        delta.checked_neg().map_err(arithmetic)?
    } else {
        delta
    };
    Ok(!size.checked_cmp(threshold).map_err(arithmetic)?.is_lt())
}

// Only earlier closes enter this function. Review times are nondecreasing and include
// all the month's settlements, so no later correction can change an earlier action.
fn at_start(
    history: &[Close],
    start_ns: i64,
    threshold: ExactQty,
) -> Result<Option<Decision<'_>>, Refusal> {
    let n = history.partition_point(|c| c.review_ns <= start_ns);
    let known = &history[..n];
    let Some(last) = known.last() else {
        return Ok(None);
    };
    let flag = reaches(last.closing, threshold)?;
    Ok(Some(Decision {
        period: &last.period,
        review_ns: last.review_ns,
        known_delta_usd: last.closing,
        flag,
        check_lot: if flag {
            known.iter().rev().find_map(|c| c.changed_weight.as_deref())
        } else {
            None
        },
    }))
}

impl RollForward {
    /// Replay one fixed review threshold across the entire supplied history. Outcomes
    /// measure settlement sensitivity, not losses, benefits or management approvals.
    pub fn quarter_reviews(&self, threshold_usd: ExactQty) -> Result<Vec<Quarter<'_>>, Refusal> {
        if threshold_usd.signum() <= 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "stock review threshold must be positive USD",
            ));
        }
        let history = &self.history;
        let Some(first) = history.first() else {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "stock review requires a closed month",
            ));
        };
        for c in history {
            let day = CivilDate::from_epoch_days(c.start_ns.div_euclid(NS_PER_DAY));
            let length = i64::from(days_in_month(day.year, day.month)) * NS_PER_DAY;
            if day.day != 1
                || c.start_ns.rem_euclid(NS_PER_DAY) != 0
                || c.start_ns.checked_add(length) != Some(c.end_ns)
                || c.period != format!("{:04}-{:02}", day.year, day.month)
            {
                return Err(mismatch(format!(
                    "{} must be a full UTC calendar month named YYYY-MM for quarterly review",
                    c.period
                )));
            }
        }
        let mut rows = Vec::new();
        let mut index = 0;
        let mut day = CivilDate::from_epoch_days(first.start_ns.div_euclid(NS_PER_DAY));
        loop {
            let offset = (day.month - 1) % 3;
            day.month -= offset;
            let start_ns = day
                .to_epoch_days()
                .checked_mul(NS_PER_DAY)
                .ok_or_else(|| mismatch("quarter start outside timestamp range"))?;
            let decision = at_start(&history[..index], start_ns, threshold_usd)?;
            let months = (history.len() - index).min(usize::from(3 - offset));
            let window = &history[index..index + months];
            let mut row = Quarter {
                label: format!("{}Q{}", day.year, 1 + (day.month - 1) / 3),
                start_ns,
                decision,
                months,
                outcome: None,
            };
            // When the history ends at quarter close, include the following start
            // with no outcome. No target-quarter data is needed to take this action.
            let (Some(open), Some(close)) = (window.first(), window.last()) else {
                rows.push(row);
                break;
            };
            let issued = window
                .iter()
                .try_fold(ZERO, |sum, c| sum.checked_add(c.issued))
                .map_err(arithmetic)?;
            if open.opening.checked_sub(issued).map_err(arithmetic)? != close.closing {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    "quarterly stock cost differences do not reconcile",
                ));
            }
            row.outcome = Some(Outcome {
                first_period: &open.period,
                last_period: &close.period,
                available_ns: close.review_ns,
                opening_delta_usd: open.opening,
                issued_delta_usd: issued,
                closing_delta_usd: close.closing,
                count_minus_replay: close.count_minus_replay,
                reached_threshold: (months == 3)
                    .then(|| reaches(close.closing, threshold_usd))
                    .transpose()?,
            });
            rows.push(row);
            index += months;
            day = CivilDate::from_epoch_days(close.end_ns.div_euclid(NS_PER_DAY));
            if !(day.month - 1).is_multiple_of(3) {
                break;
            }
        }
        Ok(rows)
    }
}
