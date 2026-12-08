//! DESIGN (BD-059/345): sales-weighted quarterly rates from two cumulative periods.
//! Determinism: Exact
//! The same sales variable occurs in numerator and denominator; independent interval division would
//! lose that dependence. A positive denominator makes the ratio linear-fractional in each coordinate,
//! so its extrema over the four printed rounding boxes occur at vertices.

use fmine_numerics::exact_feas::Rat;

use super::{
    AdditivityClass, Claim, CostRateUnit, EvidenceClass, Interval, Period, Printed, RefusalCode,
    Representation, Result, SpatialSupport, checked, refusal, validate_source,
};

pub const RULE: &str = "public-disclosure.sales-weighted-quarter-rate/1";
pub const ASSUMPTION: &str = "Both cumulative rates use the same issuer-reported cost definition and matching sold-gold denominator in one filing. The quarter numerator is the difference of implied cumulative costs; credit treatment and accounting-definition equivalence are not independently established.";
pub const COPPER_RULE: &str = "public-disclosure.copper-sales-weighted-quarter-rate/1";
pub const COPPER_ASSUMPTION: &str = "Both cumulative rates use the same issuer-reported cost definition and matching sold-copper denominator in millions of pounds in one filing. The quarter numerator is the difference of implied cumulative costs; credit treatment and accounting-definition equivalence are not independently established. No production denominator or tonne/pound conversion is inferred.";

pub const PERIOD_RULE: &str = "public-disclosure.sales-weighted-period-rate/1";
pub const PERIOD_ASSUMPTION: &str = "Each quarter uses the same issuer cost definition and matching sold-metal denominator in one filing. The cumulative numerator is the sum of implied quarterly costs. Credit treatment and accounting-definition equivalence remain unverified.";

/// The adapter authenticates the selected documents before choosing this derivation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PeriodSources {
    OneFiling,
    QuarterMatchedReleases,
}

impl PeriodSources {
    pub const fn rule(self) -> &'static str {
        match self {
            Self::OneFiling => PERIOD_RULE,
            Self::QuarterMatchedReleases => {
                "public-disclosure.quarter-release-weighted-period-rate/1"
            }
        }
    }

    pub const fn assumption(self) -> &'static str {
        match self {
            Self::OneFiling => PERIOD_ASSUMPTION,
            Self::QuarterMatchedReleases => {
                "Each rate and its sales are reported together in a registered release matching the printed quarter and published on or after quarter end. Combining quarters assumes a consistent issuer cost definition and site perimeter across releases. The source registry does not certify first publication or amendment status."
            }
        }
    }
}

/// The rate family fixes the sold-metal unit; the common cumulative sales scale cancels.
#[must_use]
pub fn family_unit(family: &str) -> Option<CostRateUnit> {
    match family {
        "aisc_per_oz"
        | "tcc_per_oz"
        | "tcc_by_product_per_oz"
        | "tcc_co_product_per_oz"
        | "cos_per_oz" => Some(CostRateUnit::GoldKoz),
        "aisc_per_lb" | "c1_per_lb" | "cos_per_lb" => Some(CostRateUnit::CopperMillionPounds),
        _ => None,
    }
}

#[must_use]
pub const fn rule(unit: CostRateUnit) -> &'static str {
    match unit {
        CostRateUnit::GoldKoz => RULE,
        CostRateUnit::CopperMillionPounds => COPPER_RULE,
    }
}

#[must_use]
pub const fn assumption(unit: CostRateUnit) -> &'static str {
    match unit {
        CostRateUnit::GoldKoz => ASSUMPTION,
        CostRateUnit::CopperMillionPounds => COPPER_ASSUMPTION,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PrintedPeriod {
    pub rate: Printed,
    pub sales: Printed,
}

/// Exact closed enclosure of `(current.rate*current.sales - prior.rate*prior.sales) /
/// (current.sales - prior.sales)`. Both sales boxes and the entire difference must be positive.
/// Rates may be signed; the common sales scale cancels and no unit conversion occurs.
pub fn bounds(prior: PrintedPeriod, current: PrintedPeriod) -> Result<Interval> {
    let boxes = [prior.rate, prior.sales, current.rate, current.sales].map(|value| {
        value.interval().map_err(|_| {
            refusal(
                RefusalCode::NumericalCertificateFailed207,
                "invalid or overflowing printed cost-rate enclosure",
            )
        })
    });
    let [pr, pq, cr, cq] = boxes;
    let [pr, pq, cr, cq] = [pr?, pq?, cr?, cq?];
    if pq.lo.signum() <= 0
        || cq.lo.signum() <= 0
        || checked(cq.lo.checked_sub(pq.hi))?.signum() <= 0
    {
        return Err(refusal(
            RefusalCode::NonIdentifiableAttribution104,
            "cumulative and incremental sold-metal enclosures must be strictly positive",
        ));
    }
    let mut range: Option<Interval> = None;
    for a in [pr.lo, pr.hi] {
        for b in [pq.lo, pq.hi] {
            for c in [cr.lo, cr.hi] {
                for d in [cq.lo, cq.hi] {
                    let numerator =
                        checked(c.checked_mul(d))?.checked_sub(checked(a.checked_mul(b))?);
                    let value =
                        checked(checked(numerator)?.checked_div(checked(d.checked_sub(b))?))?;
                    if let Some(interval) = &mut range {
                        if checked(value.checked_cmp(interval.lo))?.is_lt() {
                            interval.lo = value;
                        }
                        if checked(value.checked_cmp(interval.hi))?.is_gt() {
                            interval.hi = value;
                        }
                    } else {
                        range = Some(Interval {
                            lo: value,
                            hi: value,
                            lo_strict: false,
                            hi_strict: false,
                        });
                    }
                }
            }
        }
    }
    range.ok_or_else(|| {
        refusal(
            RefusalCode::NumericalCertificateFailed207,
            "cost-rate enclosure has no checked vertices",
        )
    })
}

/// Quarterly sales occur in both the numerator and denominator. For positive weights the mean
/// increases with every rate. At fixed rate endpoints it is linear-fractional in each weight,
/// hence its extrema occur at weight vertices (at most sixteen for a full year).
fn period_bounds(quarters: &[PrintedPeriod]) -> Result<Interval> {
    if !(2..=4).contains(&quarters.len()) {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "expected two to four quarters",
        ));
    }
    let boxes = quarters
        .iter()
        .map(|q| {
            let interval = |p: Printed| {
                p.interval()
                    .map_err(|e| refusal(RefusalCode::NumericalCertificateFailed207, &e))
            };
            let sales = interval(q.sales)?;
            if sales.lo.signum() <= 0 {
                return Err(refusal(
                    RefusalCode::NonIdentifiableAttribution104,
                    "every quarter needs a strictly positive sold-metal enclosure",
                ));
            }
            Ok((interval(q.rate)?, sales))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut range: Option<Interval> = None;
    for vertex in 0..(1 << boxes.len()) {
        let (mut low, mut high, mut sales_sum) = (
            Rat::from_integer(0),
            Rat::from_integer(0),
            Rat::from_integer(0),
        );
        for (i, (rate, sales)) in boxes.iter().enumerate() {
            let weight = if vertex & (1 << i) == 0 {
                sales.lo
            } else {
                sales.hi
            };
            low = checked(low.checked_add(checked(rate.lo.checked_mul(weight))?))?;
            high = checked(high.checked_add(checked(rate.hi.checked_mul(weight))?))?;
            sales_sum = checked(sales_sum.checked_add(weight))?;
        }
        let lo = checked(low.checked_div(sales_sum))?;
        let hi = checked(high.checked_div(sales_sum))?;
        if let Some(range) = &mut range {
            if checked(lo.checked_cmp(range.lo))?.is_lt() {
                range.lo = lo;
            }
            if checked(hi.checked_cmp(range.hi))?.is_gt() {
                range.hi = hi;
            }
        } else {
            range = Some(Interval {
                lo,
                hi,
                lo_strict: false,
                hi_strict: false,
            });
        }
    }
    range.ok_or_else(|| {
        refusal(
            RefusalCode::NumericalCertificateFailed207,
            "no checked sales vertices",
        )
    })
}

/// The adapter binds each printed value and calendar quarter to its canonical source Claim.
pub struct SourcePeriod<'a, T> {
    pub period: Period,
    pub rate: &'a Claim<T>,
    pub sales: &'a Claim<T>,
    pub printed: PrintedPeriod,
}

/// Reconstruct a cumulative reported cost rate from all its constituent quarters in calendar order.
pub fn derive_period<T>(
    family: &str,
    target: Period,
    quarters: &[SourcePeriod<'_, T>],
) -> Result<Claim<Interval>> {
    derive_period_from(family, target, quarters, PeriodSources::OneFiling)
}

pub fn derive_period_from<T>(
    family: &str,
    target: Period,
    quarters: &[SourcePeriod<'_, T>],
    policy: PeriodSources,
) -> Result<Claim<Interval>> {
    if family_unit(family).is_none()
        || target.year == 0
        || target.first_month != 1
        || !matches!(target.last_month, 6 | 9 | 12)
        || quarters.len() != usize::from(target.last_month / 3)
    {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "period cost rate requires H1, 9M or FY with every quarter",
        ));
    }
    for (q, first_month) in quarters.iter().zip([1, 4, 7, 10]) {
        if q.period
            != (Period {
                year: target.year,
                first_month,
                last_month: first_month + 2,
            })
        {
            return Err(refusal(
                RefusalCode::BasisMismatch105,
                "cost-rate quarters must cover the target once in calendar order",
            ));
        }
    }
    let sources = quarters
        .iter()
        .flat_map(|q| [q.rate, q.sales])
        .collect::<Vec<_>>();
    let prints = quarters.iter().map(|q| q.printed).collect::<Vec<_>>();
    claim(
        family,
        target,
        &sources,
        || period_bounds(&prints),
        policy.rule(),
        policy.assumption(),
    )
}

/// Four canonical source Claims in role order: prior rate, prior sales, current rate, current sales.
/// The adapter checks that printed values, calendar support, issuer, site, ownership and filing match.
/// This constructor retains all four parents and never upgrades their evidence or calibration state.
pub fn derive<T>(
    family: &str,
    target: Period,
    sources: [&Claim<T>; 4],
    prior: PrintedPeriod,
    current: PrintedPeriod,
) -> Result<Claim<Interval>> {
    let unit = family_unit(family).ok_or_else(|| {
        refusal(
            RefusalCode::BasisMismatch105,
            "sales-weighted quarter requires a gold AISC/TCC/cost-of-sales or copper AISC/C1/cost-of-sales family",
        )
    })?;
    if target.year == 0
        || !matches!(
            (target.first_month, target.last_month),
            (4, 6) | (7, 9) | (10, 12)
        )
    {
        return Err(refusal(
            RefusalCode::BasisMismatch105,
            "sales-weighted quarter requires Q2, Q3 or Q4",
        ));
    }
    claim(
        family,
        target,
        &sources,
        || bounds(prior, current),
        rule(unit),
        assumption(unit),
    )
}

fn claim<T>(
    family: &str,
    target: Period,
    sources: &[&Claim<T>],
    calculate: impl FnOnce() -> Result<Interval>,
    rule: &str,
    assumption: &str,
) -> Result<Claim<Interval>> {
    let first = sources[0];
    let mut evidence = first.evidence.meet(EvidenceClass::Derived);
    let mut epistemic = first.epistemic;
    let mut state = first.state;
    let mut confidentiality = first.confidentiality().clone();
    let (mut terms, mut parents, mut anchors) = (Vec::new(), Vec::new(), Vec::new());
    for (index, source) in sources.iter().copied().enumerate() {
        validate_source(source, &source.metric_key, source.value_tag())?;
        let expected = if index.is_multiple_of(2) {
            AdditivityClass::IntensiveWeighted
        } else {
            AdditivityClass::ExtensiveAdditive
        };
        if source.additivity != expected || parents.contains(&source.claim_id) {
            return Err(refusal(
                RefusalCode::NonAdditiveAverage103,
                "cost-rate operands require distinct weighted rates and extensive sold-metal quantities",
            ));
        }
        evidence = evidence.meet(source.evidence);
        epistemic = epistemic.and(source.epistemic);
        state = state.and(source.state);
        confidentiality = confidentiality.join(source.confidentiality());
        parents.push(source.claim_id);
        anchors.extend(source.anchors.iter().cloned());
        for term in &source.uu_terms {
            if !terms.contains(term) {
                terms.push(term.clone());
            }
        }
    }
    let interval = calculate()?;
    let tag = format!(
        "{family}:{}:{}-{}:{}/{}:{}/{}:{}",
        target.year,
        target.first_month,
        target.last_month,
        interval.lo.num(),
        interval.lo.den(),
        interval.hi.num(),
        interval.hi.den(),
        assumption
    );
    anchors.sort();
    anchors.dedup();
    Ok(Claim::new(
        rule,
        interval,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::IntensiveWeighted,
        evidence,
        epistemic,
        state,
        confidentiality,
        terms,
        parents,
        anchors,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_numerics::exact_feas::Rat;

    fn period(rate: i128, sales: i128) -> PrintedPeriod {
        PrintedPeriod {
            rate: Printed {
                value: Rat::from_integer(rate),
                step: Rat::from_integer(1),
            },
            sales: Printed {
                value: Rat::from_integer(sales),
                step: Rat::from_integer(2),
            },
        }
    }

    #[test]
    fn exact_weighted_quarter_preserves_shared_sales_dependence_and_signed_rates() {
        // Independent monotonic form: current_rate + (current_rate-prior_rate)*prior_sales/delta_sales.
        // Minimum = 19.5 + 9*99/102; maximum = 20.5 + 11*101/98.
        let result = bounds(period(10, 100), period(20, 200)).unwrap();
        assert_eq!(result.lo, Rat::new(480, 17).unwrap());
        assert_eq!(result.hi, Rat::new(1560, 49).unwrap());
        let negative = bounds(period(-10, 100), period(-20, 200)).unwrap();
        assert_eq!(negative.lo, Rat::new(-1560, 49).unwrap());
        assert_eq!(negative.hi, Rat::new(-480, 17).unwrap());
        let mut scaled = [period(10, 200), period(20, 400)];
        for item in &mut scaled {
            item.sales.step = Rat::from_integer(4);
        }
        assert_eq!(bounds(scaled[0], scaled[1]).unwrap(), result);
    }

    #[test]
    fn cumulative_rate_uses_sales_weights_and_preserves_signed_rounding_extrema() {
        // The first rate is lower throughout its box. The minimum uses its largest sales and
        // the other quarter's smallest sales; the maximum reverses the two sales endpoints.
        let result = period_bounds(&[period(-10, 10), period(30, 30)]).unwrap();
        assert_eq!(result.lo, Rat::new(37, 2).unwrap());
        assert_eq!(result.hi, Rat::new(43, 2).unwrap());
        let equal = period_bounds(&[period(5, 100); 4]).unwrap();
        assert_eq!(equal.lo, Rat::new(9, 2).unwrap());
        assert_eq!(equal.hi, Rat::new(11, 2).unwrap());
        assert_eq!(
            period_bounds(&[period(2, 1), period(5, 100)])
                .unwrap_err()
                .code,
            "FMINE-REF-104"
        );
        assert_eq!(
            period_bounds(&[period(5, 100)]).unwrap_err().code,
            "FMINE-REF-105"
        );
    }

    #[test]
    fn uncertain_zero_increment_unknown_precision_and_overflow_refuse() {
        for current in [period(20, 99), period(20, 100), period(20, 102)] {
            assert_eq!(
                bounds(period(10, 100), current).unwrap_err().code,
                "FMINE-REF-104"
            );
        }
        assert_eq!(
            bounds(period(10, 0), period(20, 200)).unwrap_err().code,
            "FMINE-REF-104"
        );
        let mut prior = period(10, 100);
        prior.rate.step = Rat::from_integer(0);
        assert_eq!(
            bounds(prior, period(20, 200)).unwrap_err().code,
            "FMINE-REF-207"
        );
        prior = period(i128::MAX, 100);
        assert_eq!(
            bounds(prior, period(20, 200)).unwrap_err().code,
            "FMINE-REF-207"
        );
    }
}
