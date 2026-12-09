//! Bounded Fieller confidence sets for same-channel reconciliation factors (BD-148, plan §20.4).
//! Determinism: DeterministicPerIsa

use super::{ExtensiveChannel, LinearReconResult, VariableKey};
use crate::{FactorRatio, Probability, ZScore};
use fmine_core::det;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

#[derive(Debug)]
pub struct FactorBounds {
    /// Ratio of reconciled point estimates.
    pub estimate: Qty<FactorRatio>,
    pub lower: Qty<FactorRatio>,
    pub upper: Qty<FactorRatio>,
}

fn channel(key: &VariableKey) -> &ExtensiveChannel {
    match key {
        VariableKey::Stream { channel, .. }
        | VariableKey::InventoryDelta { channel, .. }
        | VariableKey::Named { channel, .. } => channel,
    }
}

fn numerical(reason: &str) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, reason)
}

/// Two-sided standard-normal critical value for a validated confidence level in (0, 1).
#[derive(Clone, Copy, Debug)]
pub struct GaussianConfidence {
    critical_value: f64,
}

impl TryFrom<f64> for GaussianConfidence {
    type Error = Refusal;

    fn try_from(level: f64) -> Result<Self, Refusal> {
        if !(level > 0.0 && level < 1.0) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "Gaussian confidence level must be between zero and one",
            ));
        }
        let upper = 0.5 + 0.5 * level;
        let critical_value = if upper < 1.0 {
            det::norm_ppf(upper)
        } else {
            // The representable lower tail remains available when the upper probability rounds to 1.
            -det::norm_ppf(0.5 * (1.0 - level))
        };
        if !critical_value.is_finite() || critical_value <= 0.0 {
            return Err(numerical("Gaussian critical value is not representable"));
        }
        Ok(Self { critical_value })
    }
}

impl TryFrom<Qty<Probability>> for GaussianConfidence {
    type Error = Refusal;

    fn try_from(level: Qty<Probability>) -> Result<Self, Refusal> {
        Self::try_from(level.value())
    }
}

impl GaussianConfidence {
    #[must_use]
    pub fn critical_value(self) -> Qty<ZScore> {
        Qty::new(self.critical_value)
    }
}

/// Invert the Gaussian contrast test |N - rD| <= z * sd(N - rD) at the stated confidence level.
/// The certificate admits finite endpoints only. Refuse an unbounded set when the
/// denominator is compatible with zero at that level.
pub fn posterior_factor(
    fit: &LinearReconResult,
    numerator: &VariableKey,
    denominator: &VariableKey,
    confidence: GaussianConfidence,
) -> Result<FactorBounds, Refusal> {
    if channel(numerator) != channel(denominator) {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "F-factor numerator '{}' and denominator '{}' require the same extensive channel",
                numerator.canonical_id(),
                denominator.canonical_id()
            ),
        ));
    }
    let index = |key| {
        fit.index_of(key)
            .ok_or_else(|| numerical("F-factor variable missing from reconciliation"))
    };
    let i = index(numerator)?;
    let j = index(denominator)?;
    let count = fit.variables.len();
    bounded_ratio(
        fit.estimates[i].value(),
        fit.estimates[j].value(),
        fit.posterior_covariance[i * count + i].value(),
        fit.posterior_covariance[j * count + j].value(),
        fit.posterior_covariance[i * count + j].value(),
        confidence.critical_value().value(),
    )
}

fn bounded_ratio(
    n: f64,
    d: f64,
    vn: f64,
    vd: f64,
    cov: f64,
    z: f64,
) -> Result<FactorBounds, Refusal> {
    if ![n, d, vn, vd, cov, z].iter().all(|x| x.is_finite()) || vn < 0.0 || vd < 0.0 || z <= 0.0 {
        return Err(numerical(
            "invalid Gaussian F-factor inputs or confidence threshold",
        ));
    }
    if d <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "F-factor reconciled denominator must be strictly positive",
        ));
    }
    let sn = det::sqrt(vn);
    let sd = det::sqrt(vd);
    let rho = if sn == 0.0 || sd == 0.0 {
        if cov != 0.0 {
            return Err(numerical(
                "nonzero F-factor covariance for a deterministic quantity",
            ));
        }
        0.0
    } else {
        let correlation = cov / sn.max(sd) / sn.min(sd);
        if correlation.abs() > 1.0 + 64.0 * f64::EPSILON || !correlation.is_finite() {
            return Err(numerical(
                "F-factor covariance violates the correlation bound",
            ));
        }
        correlation.clamp(-1.0, 1.0)
    };
    let b = z * (sd / d);
    if b >= 1.0 {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            "Fieller confidence set is unbounded: denominator interval includes zero at the stated confidence level",
        ));
    }
    let estimate = n / d;
    let uncertainty = z * (sn / d);
    let scale = estimate.abs().max(uncertainty);
    if !scale.is_finite() {
        return Err(numerical(
            "F-factor ratio or uncertainty exceeds binary64 range",
        ));
    }
    if scale == 0.0 {
        return Ok(FactorBounds {
            estimate: Qty::new(estimate),
            lower: Qty::new(0.0),
            upper: Qty::new(0.0),
        });
    }
    // Normalize before squaring. For A*r² - 2B*r + C = 0, calculate the smaller root
    // from the product C/A to avoid losing a small endpoint to cancellation.
    let x = estimate / scale;
    let s = uncertainty / scale;
    let a = (1.0 - b) * (1.0 + b);
    let center = x - rho * s * b;
    let c = (x - s) * (x + s);
    let radius = det::hypot(
        x * b - rho * s,
        s * det::sqrt((1.0 - rho) * (1.0 + rho) * a),
    );
    let sum = center + radius.copysign(center);
    let (r1, r2) = if sum == 0.0 {
        (0.0, 0.0)
    } else {
        (scale * (sum / a), scale * (c / sum))
    };
    if !r1.is_finite() || !r2.is_finite() {
        return Err(numerical(
            "F-factor confidence endpoints exceed binary64 range",
        ));
    }
    Ok(FactorBounds {
        estimate: Qty::new(estimate),
        lower: Qty::new(r1.min(r2)),
        upper: Qty::new(r1.max(r2)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints_invert_the_joint_gaussian_contrast_under_both_covariance_signs() {
        for covariance in [-0.12, 0.0, 0.12] {
            let r = bounded_ratio(5.0, 2.0, 0.64, 0.09, covariance, 1.96).unwrap();
            assert_eq!(r.estimate.value(), 2.5);
            assert!(r.lower.value() < 2.5 && 2.5 < r.upper.value());
            for x in [r.lower.value(), r.upper.value()] {
                let residual = (5.0 - 2.0 * x).powi(2)
                    - 1.96_f64.powi(2) * (0.64 - 2.0 * x * covariance + x * x * 0.09);
                assert!(residual.abs() < 1e-12);
            }
        }
    }
    #[test]
    fn deterministic_perfectly_correlated_and_weak_denominator_controls() {
        let fixed = bounded_ratio(2.0, 4.0, 0.25, 0.0, 0.0, 2.0).unwrap();
        assert_eq!((fixed.lower.value(), fixed.upper.value()), (0.25, 0.75));
        let equal = bounded_ratio(7.0e80, 7.0e80, 1.0e160, 1.0e160, 1.0e160, 2.0).unwrap();
        assert!(
            (equal.lower.value() - 1.0).abs() < 1e-14 && (equal.upper.value() - 1.0).abs() < 1e-14
        );
        for d in [1.0, 2.0] {
            assert_eq!(
                bounded_ratio(2.0, d, 1.0, 1.0, 0.0, 2.0).unwrap_err().code,
                "FMINE-REF-202"
            );
        }
        assert_eq!(
            bounded_ratio(2.0, 4.0, 1.0, 1.0, 1.01, 2.0)
                .unwrap_err()
                .code,
            "FMINE-REF-207"
        );
    }
}
