//! Original FrankenMining code (not lifted). Upstream analogue: frankensim crates/fs-evidence/src/lib.rs @ 20463525d (not copied).
//! The colour a class may carry: the last column of the `§7.1` table (`BD-037`, `BD-038`).

use crate::color::{Color, ColorRank, IntervalOp, compose, validate_color_payload};
use crate::epistemic::{AoaStatus, EvidenceClass};
use crate::{Refusal, RefusalCode};

/// Projects a class onto a colour, given the colour its anchor or inputs support.
///
/// `Assertion` gets none: it is refused as a colour leaf until reviewed. A class that §7.1 lets stand on an anchor keeps
/// `basis`, up to the colour its row names: `ModelledCalibrated` and a transfer inside its AOA stand at most on
/// `Validated`, so a `Verified` basis is ignored for them (bd-wiaq). Measured or derived quantities may carry an
/// independently established interval enclosure. A malformed payload cannot supply a colour.
/// Every other class is `Estimated`, and a `basis` stronger than that is ignored, so a caller cannot raise a colour by
/// supplying one. With no `basis` there is nothing to stand on, so the spread is unbounded.
#[must_use]
pub fn project_color(evidence: EvidenceClass, basis: Option<&Color>) -> Option<Color> {
    let unbounded = |estimator: &str| {
        Some(Color::Estimated {
            estimator: estimator.to_string(),
            dispersion: f64::INFINITY,
        })
    };
    let anchored = matches!(
        evidence,
        EvidenceClass::Measured
            | EvidenceClass::Derived
            | EvidenceClass::ModelledCalibrated
            | EvidenceClass::Transferred {
                aoa: AoaStatus::Inside
            }
    );
    let validated_at_most = matches!(
        evidence,
        EvidenceClass::ModelledCalibrated
            | EvidenceClass::Transferred {
                aoa: AoaStatus::Inside
            }
    );
    match (evidence, basis) {
        (EvidenceClass::Assertion { .. }, _) => None,
        (EvidenceClass::Assumed, _) => unbounded("class:assumed"),
        (_, Some(color)) if validated_at_most && color.rank() > ColorRank::Validated => {
            unbounded("class:validated_at_most")
        }
        (_, Some(color)) if anchored || color.rank() == ColorRank::Estimated => {
            validate_color_payload(color).ok().map(|()| color.clone())
        }
        _ => unbounded("class:unanchored"),
    }
}

/// NL-1 headline colour reduction (`§7.3`, plan line 662 & line 4823): returns the weakest
/// [`ColorRank`] across all validated input colours.
///
/// Refuses an empty slice (`FMINE-REF-201`) or any malformed colour payload (`FMINE-REF-109`) so a
/// headline can never launder strength past its weakest backing evidence.
pub fn weakest_color_rank<'a>(
    colors: impl IntoIterator<Item = &'a Color>,
) -> Result<ColorRank, Refusal> {
    let mut weakest: Option<ColorRank> = None;
    for color in colors {
        validate_color_payload(color).map_err(|e| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("weakest_color_rank: {e}"),
            )
        })?;
        let r = color.rank();
        weakest = Some(match weakest {
            Some(prev) => prev.min(r),
            None => r,
        });
    }
    weakest.ok_or_else(|| {
        Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "weakest_color_rank requires at least one backing colour",
        )
    })
}

/// NL-1 headline [`Color`] reduction (`§7.3`): validates every input colour and composes them
/// conservatively via [`compose`] with [`IntervalOp::Hull`], never exceeding the weakest input rank
/// and demoting disjoint validated regimes to [`Color::Estimated`].
pub fn weakest_color<'a>(colors: impl IntoIterator<Item = &'a Color>) -> Result<Color, Refusal> {
    let mut acc: Option<Color> = None;
    for color in colors {
        validate_color_payload(color).map_err(|e| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("weakest_color: {e}"),
            )
        })?;
        acc = Some(match acc {
            None => color.clone(),
            Some(prev) => compose(&prev, color, IntervalOp::Hull),
        });
    }
    acc.ok_or_else(|| {
        Refusal::new(
            RefusalCode::NoClaimInDomain201,
            "weakest_color requires at least one backing colour",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ValidityDomain;
    use crate::epistemic::AssertionSource;

    fn validated() -> Color {
        Color::Validated {
            regime: ValidityDomain::unconstrained().with("feed_grade", 1.0, 3.0),
            dataset: "qaqc-2026".to_string(),
        }
    }

    fn estimated() -> Color {
        Color::Estimated {
            estimator: "kriging".to_string(),
            dispersion: 0.2,
        }
    }

    fn is_unbounded(color: Option<Color>) -> bool {
        matches!(color, Some(Color::Estimated { dispersion, .. }) if dispersion.is_infinite())
    }

    #[test]
    fn test_assertion_is_refused_as_a_colour_leaf_whatever_its_basis() {
        for source in [
            AssertionSource::Agent,
            AssertionSource::Extraction,
            AssertionSource::Issuer,
            AssertionSource::Secondary,
        ] {
            let class = EvidenceClass::Assertion { source };
            assert_eq!(project_color(class, None), None);
            assert_eq!(project_color(class, Some(&validated())), None);
        }
    }

    #[test]
    fn test_assumed_is_estimated_with_unbounded_dispersion() {
        assert!(is_unbounded(project_color(EvidenceClass::Assumed, None)));
        assert!(is_unbounded(project_color(
            EvidenceClass::Assumed,
            Some(&validated())
        )));
        assert!(is_unbounded(project_color(
            EvidenceClass::Assumed,
            Some(&estimated())
        )));
    }

    #[test]
    fn test_anchored_classes_keep_a_validated_basis_and_need_one() {
        for class in [
            EvidenceClass::Measured,
            EvidenceClass::Derived,
            EvidenceClass::ModelledCalibrated,
            EvidenceClass::Transferred {
                aoa: AoaStatus::Inside,
            },
        ] {
            assert_eq!(project_color(class, Some(&validated())), Some(validated()));
            assert!(is_unbounded(project_color(class, None)), "{class:?}");
        }
    }

    /// §7.1 projects `ModelledCalibrated` and an in-AOA transfer to Validated and reserves Verified for interval
    /// enclosures, so a Verified basis cannot colour them Verified (bd-wiaq). Weaker bases still stand.
    #[test]
    fn test_calibrated_and_in_aoa_transfer_ignore_a_verified_basis() {
        let verified = Color::Verified { lo: 1.0, hi: 2.0 };
        for class in [
            EvidenceClass::ModelledCalibrated,
            EvidenceClass::Transferred {
                aoa: AoaStatus::Inside,
            },
        ] {
            assert!(
                is_unbounded(project_color(class, Some(&verified))),
                "{class:?}"
            );
            assert_eq!(project_color(class, Some(&validated())), Some(validated()));
            assert_eq!(project_color(class, Some(&estimated())), Some(estimated()));
        }
    }

    /// §7.1 permits an interval enclosure. A measurement label alone cannot produce one.
    #[test]
    fn test_measured_and_derived_keep_a_verified_basis() {
        let verified = Color::Verified { lo: 1.0, hi: 2.0 };
        for class in [EvidenceClass::Measured, EvidenceClass::Derived] {
            assert_eq!(
                project_color(class, Some(&verified)),
                Some(verified.clone())
            );
        }
    }

    #[test]
    fn test_projection_refuses_malformed_enclosures_regimes_and_spreads() {
        for basis in [
            Color::Verified { lo: 5.0, hi: 2.0 },
            Color::Verified {
                lo: f64::NAN,
                hi: 2.0,
            },
            Color::Validated {
                regime: ValidityDomain::unconstrained(),
                dataset: "lab".into(),
            },
            Color::Estimated {
                estimator: "test".into(),
                dispersion: -1.0,
            },
        ] {
            for class in [EvidenceClass::Measured, EvidenceClass::Derived] {
                assert_eq!(project_color(class, Some(&basis)), None);
            }
        }
    }

    #[test]
    fn test_unanchored_classes_never_rise_above_estimated() {
        for class in [
            EvidenceClass::ModelledUncalibrated,
            EvidenceClass::Elicited,
            EvidenceClass::Transferred {
                aoa: AoaStatus::Outside,
            },
            EvidenceClass::Transferred {
                aoa: AoaStatus::NotAssessed,
            },
        ] {
            assert!(is_unbounded(project_color(class, Some(&validated()))));
            assert_eq!(project_color(class, Some(&estimated())), Some(estimated()));
            let verified = Color::Verified { lo: 1.0, hi: 2.0 };
            assert!(is_unbounded(project_color(class, Some(&verified))));
        }
    }

    #[test]
    fn test_weakest_color_enforces_nl1_and_refuses_empty_or_malformed() {
        let v_ok = Color::Verified { lo: 1.0, hi: 2.0 };
        let val_a = validated();
        let val_disjoint = Color::Validated {
            regime: ValidityDomain::unconstrained().with("feed_grade", 5.0, 9.0),
            dataset: "qaqc-2026-b".to_string(),
        };
        let est = estimated();

        assert_eq!(
            weakest_color_rank(&[v_ok.clone(), val_a.clone(), est.clone()]),
            Ok(ColorRank::Estimated)
        );
        assert_eq!(
            weakest_color_rank(&[v_ok.clone(), val_a.clone()]),
            Ok(ColorRank::Validated)
        );
        assert_eq!(
            weakest_color_rank(std::slice::from_ref(&v_ok)),
            Ok(ColorRank::Verified)
        );

        let composed_ok = weakest_color(&[v_ok.clone(), val_a.clone()]).expect("valid compose");
        assert_eq!(composed_ok.rank(), ColorRank::Validated);

        // Disjoint validated regimes auto-demote to Estimated under NL-1.
        let disjoint = weakest_color(&[val_a, val_disjoint]).expect("disjoint compose");
        assert_eq!(disjoint.rank(), ColorRank::Estimated);

        // Empty set refuses (FMINE-REF-201).
        let empty: [&Color; 0] = [];
        assert_eq!(
            weakest_color_rank(empty).expect_err("empty").code,
            "FMINE-REF-201"
        );
        assert_eq!(
            weakest_color(empty).expect_err("empty").code,
            "FMINE-REF-201"
        );

        // Malformed payload refuses (FMINE-REF-109).
        let bad = Color::Verified { lo: 5.0, hi: 1.0 };
        assert_eq!(
            weakest_color(&[v_ok, bad]).expect_err("malformed").code,
            "FMINE-REF-109"
        );
    }
}
