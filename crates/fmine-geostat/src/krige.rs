//! Ordinary kriging to GSLIB `kt3d`'s conventions: the declared estimator `Estimator::DeclaredOk` (`BD-238`,
//! plan §13.1, PO-STRATA-5).
//!
//! Determinism: BitwisePortable (`+ − × ÷` and `sqrt`, with the model's `exp` through `fmine_core::det` and the
//! Cholesky factorization of `fmine_numerics`; every sum runs in a fixed order).
//!
//! The conventions are `kt3d`'s with `ktype` 1 and no octants, drift or per-hole limit:
//! - The neighbourhood is the samples inside the search ellipsoid, its surface included, nearest first by the
//!   ellipsoid's scaled distance (ties in sample order), at most `max_samples` of them. A target with fewer than
//!   `min_samples`, or with only one, is unestimated: with one sample the unbiasedness constraint alone fixes
//!   the weight, and `kt3d` leaves such a block unestimated.
//! - A point target, or a block discretised by one point at its centre, takes the model's covariance, which is
//!   the total sill at the zero lag. So point kriging returns a sample's value, with zero variance, at its
//!   location.
//! - A block of more than one discretisation point uses averages of the covariance without the nugget. Between a
//!   sample and the block, the average is over the points; within the block, it is over every pair of points.
//!   The points sit at the centres of `points` equal sub-cells along each axis of the block.
//! - The weights λ solve Cλ + μ1 = c̄ with Σλ = 1. C is the covariance between samples, c̄ the covariance
//!   between each sample and the target, and μ the Lagrange multiplier. The estimate is Σλz, and the kriging
//!   variance is C̄(V, V) − Σλc̄ − μ.
//!
//! The system is solved as C a = c̄ and C b = 1 by Cholesky factorization, after both sides are divided by the
//! total sill, with μ = (Σa − 1) / Σb and λ = a − μb. `kt3d` solves the bordered system by Gaussian elimination.
//! The two agree to rounding.

use fmine_numerics::cholesky_solve;

use crate::model::{Model, Ranges, Rotation, check_ranges, frame};
use crate::samples::{Sample, SampleSet};
use crate::spatial_index::{AnisotropicSpatialIndex, SearchConstraints};
use crate::{GeostatError, KrigingWeight, Length, Qty, SampleValue, Variance, q3};

/// Most samples a neighbourhood may take.
pub const MAX_NEIGHBOURS: usize = 256;

/// Most discretisation points a block may have.
pub const MAX_DISCRETISATION: u32 = 1_000;

/// The search neighbourhood: an ellipsoid, given as a structure's ranges and rotation, and its sample counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Search {
    /// The ellipsoid's radii along its major, semi-major and minor axes, m.
    pub radii: Ranges,
    /// Its orientation, as GSLIB's `setrot` angles (see [`crate::model`]).
    pub rotation: Rotation,
    /// Fewest samples a target is estimated from. Below this, or with one sample, it is unestimated.
    pub min_samples: usize,
    /// Most samples taken, nearest first.
    pub max_samples: usize,
}

/// What a kriged value stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockSupport {
    /// The target point.
    Point,
    /// A block centred on the target, of `size_m` along east, north and up, discretised by `points` points along
    /// each axis.
    Block {
        /// The block's size along east, north and up, m.
        size_m: [Qty<Length>; 3],
        /// Discretisation points along each axis.
        points: [u32; 3],
    },
}

/// The declared ordinary-kriging parameters: the model, the neighbourhood and the support.
#[derive(Clone, Debug, PartialEq)]
pub struct OkParams {
    model: Model,
    search: Search,
    support: BlockSupport,
    /// The search ellipsoid's axes divided by their radii.
    search_frame: [[f64; 3]; 3],
    /// The discretisation points relative to the target; one point, the target itself, for point support.
    offsets: Vec<[f64; 3]>,
    /// C̄(V, V), the covariance of the support with itself.
    cbb: f64,
}

/// One sample's weight in an estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight {
    /// The sample's index in the sample set.
    pub sample: usize,
    /// Its kriging weight.
    pub weight: Qty<KrigingWeight>,
}

/// The result at one target.
#[derive(Clone, Debug, PartialEq)]
pub enum Kriged {
    /// An estimate.
    Estimate {
        /// Σλz, in the samples' units.
        value: Qty<SampleValue>,
        /// The kriging variance, in the samples' units squared. At a sample's own location under point support it
        /// is zero to rounding, and rounding can leave it slightly below zero; it is reported as computed.
        variance: Qty<Variance>,
        /// μ, in the samples' units squared.
        lagrange: Qty<Variance>,
        /// The weights, nearest sample first.
        weights: Vec<Weight>,
    },
    /// Too few samples in the neighbourhood: fewer than `min_samples`, or only one.
    Unestimated {
        /// The samples found.
        found: usize,
    },
}

impl OkParams {
    /// Ordinary kriging under `model`, `search` and `support`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] for a model with no sill, a search radius that is not positive and finite, an
    /// angle that is not finite, a `min_samples` of 0, a `max_samples` below `min_samples` or 2 or above
    /// [`MAX_NEIGHBOURS`], a block size that is not positive and finite, or a discretisation with an axis of no
    /// points or more than [`MAX_DISCRETISATION`] points in all.
    pub fn new(model: Model, search: Search, support: BlockSupport) -> Result<Self, GeostatError> {
        let sill = model.sill_raw();
        if sill <= 0.0 {
            return Err(GeostatError::invalid(
                "ok.model",
                "a model with no sill has no covariance to krige with",
            ));
        }
        check_ranges("ok.search", &search.radii)?;
        search.rotation.check("ok.search.rotation")?;
        if search.min_samples == 0 {
            return Err(GeostatError::invalid(
                "ok.search.min_samples",
                "0 samples; at least 1",
            ));
        }
        if search.max_samples < search.min_samples.max(2) || search.max_samples > MAX_NEIGHBOURS {
            return Err(GeostatError::invalid(
                "ok.search.max_samples",
                format!(
                    "{} samples; at least min_samples ({}) and 2, at most {MAX_NEIGHBOURS}",
                    search.max_samples, search.min_samples
                ),
            ));
        }
        let offsets = offsets(&support)?;
        let cbb = if offsets.len() == 1 {
            sill
        } else {
            let mut sum = 0.0;
            for a in &offsets {
                for b in &offsets {
                    sum += model.structured_covariance(sub(*a, *b));
                }
            }
            sum / (offsets.len() * offsets.len()) as f64
        };
        Ok(Self {
            search_frame: frame(&search.rotation, &search.radii),
            model,
            search,
            support,
            offsets,
            cbb,
        })
    }

    /// The model.
    #[must_use]
    pub const fn model(&self) -> &Model {
        &self.model
    }

    /// The search neighbourhood.
    #[must_use]
    pub const fn search(&self) -> &Search {
        &self.search
    }

    /// The support.
    #[must_use]
    pub const fn support(&self) -> &BlockSupport {
        &self.support
    }

    /// C̄(V, V): the total sill for a point, and the mean nugget-free covariance over every pair of
    /// discretisation points for a block.
    #[must_use]
    pub const fn block_covariance(&self) -> Qty<Variance> {
        Qty::new(self.cbb)
    }

    /// The indices of the samples in the neighbourhood of `target`, nearest first, at most `max_samples`.
    fn neighbours(&self, samples: &[Sample], target: [f64; 3]) -> Vec<usize> {
        let mut inside: Vec<(f64, usize)> = Vec::new();
        for (i, s) in samples.iter().enumerate() {
            let lag = sub(position(s), target);
            let mut d2 = 0.0;
            for row in &self.search_frame {
                let c = row[0] * lag[0] + row[1] * lag[1] + row[2] * lag[2];
                d2 += c * c;
            }
            if d2 <= 1.0 {
                inside.push((d2, i));
            }
        }
        inside.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        inside.truncate(self.search.max_samples);
        inside.into_iter().map(|(_, i)| i).collect()
    }

    /// The covariance between two samples, or a sample and a point target, `lag` apart: the total sill at the
    /// zero lag, the nugget-free covariance elsewhere.
    fn point_covariance(&self, lag: [f64; 3]) -> f64 {
        if lag == [0.0; 3] {
            self.model.sill_raw()
        } else {
            self.model.structured_covariance(lag)
        }
    }

    /// c̄ for a sample at `lag` from the target.
    fn target_covariance(&self, lag: [f64; 3]) -> f64 {
        if self.offsets.len() == 1 {
            return self.point_covariance(lag);
        }
        let mut sum = 0.0;
        for o in &self.offsets {
            sum += self.model.structured_covariance(sub(lag, *o));
        }
        sum / self.offsets.len() as f64
    }
}

/// Ordinary kriging of `samples` at `target` (east, north and up, m, in the samples' CRS) under `params`.
///
/// # Errors
/// [`GeostatError::Invalid`] for a target coordinate that is not finite. [`GeostatError::NotObservable`] when
/// the covariance matrix of the neighbourhood is singular, as two samples at one point make it.
pub fn ordinary(
    params: &OkParams,
    samples: &SampleSet,
    target: [Qty<Length>; 3],
) -> Result<Kriged, GeostatError> {
    let target = q3(target);
    if target.iter().any(|c| !c.is_finite()) {
        return Err(GeostatError::invalid(
            "ok.target",
            format!("{target:?} is not a finite point"),
        ));
    }
    let all = samples.samples();
    let near = params.neighbours(all, target);
    solve_ordinary_with_neighbours(params, all, target, &near)
}

/// Ordinary kriging accelerated by a prebuilt [`AnisotropicSpatialIndex`] with optional `kt3d`
/// octant caps, per-hole caps, and canonical tie-breaking (`NB-21.1`).
///
/// With [`SearchConstraints::unconstrained`] matching `params.search`, returns 100% bit-identical
/// neighbour sets, estimates, variances, Lagrange multipliers, and weights to [`ordinary`].
///
/// # Errors
/// Same as [`ordinary`], plus [`GeostatError::Invalid`] if `constraints` is invalid or
/// `index.len() != samples.samples().len()`.
pub fn ordinary_indexed(
    params: &OkParams,
    index: &AnisotropicSpatialIndex,
    samples: &SampleSet,
    target: [Qty<Length>; 3],
    constraints: &SearchConstraints,
) -> Result<Kriged, GeostatError> {
    let target_raw = q3(target);
    if target_raw.iter().any(|c| !c.is_finite()) {
        return Err(GeostatError::invalid(
            "ok.target",
            format!("{target_raw:?} is not a finite point"),
        ));
    }
    let all = samples.samples();
    if index.len() != all.len() {
        return Err(GeostatError::invalid(
            "ok.index",
            format!(
                "spatial index has {} points but sample set has {}",
                index.len(),
                all.len()
            ),
        ));
    }
    let (hits, _stats) = index.query(target, constraints)?;
    let near: Vec<usize> = hits.into_iter().map(|h| h.sample_index).collect();
    solve_ordinary_with_neighbours(params, all, target_raw, &near)
}

fn solve_ordinary_with_neighbours(
    params: &OkParams,
    all: &[Sample],
    target: [f64; 3],
    near: &[usize],
) -> Result<Kriged, GeostatError> {
    let n = near.len();
    if n < params.search.min_samples.max(2) {
        return Ok(Kriged::Unestimated { found: n });
    }
    let sill = params.model.sill_raw();
    let mut c = vec![0.0; n * n];
    for (i, &si) in near.iter().enumerate() {
        for (j, &sj) in near.iter().enumerate().take(i + 1) {
            let v = params.point_covariance(sub(position(&all[si]), position(&all[sj]))) / sill;
            c[i * n + j] = v;
            c[j * n + i] = v;
        }
    }
    let r: Vec<f64> = near
        .iter()
        .map(|&s| params.target_covariance(sub(position(&all[s]), target)) / sill)
        .collect();
    let singular = |e: fmine_evidence::Refusal| {
        GeostatError::not_observable(format!(
            "the covariance matrix of the {n} samples near {target:?} is singular (two samples at one point?): {e}"
        ))
    };
    let a = cholesky_solve(&c, &r, n).map_err(singular)?;
    let b = cholesky_solve(&c, &vec![1.0; n], n).map_err(singular)?;
    let sum_a = a.iter().fold(0.0, |t, x| t + x);
    let sum_b = b.iter().fold(0.0, |t, x| t + x);
    let mu = (sum_a - 1.0) / sum_b;
    let mut value = 0.0;
    let mut explained = 0.0;
    let mut weights = Vec::with_capacity(n);
    for (k, &s) in near.iter().enumerate() {
        let w = a[k] - mu * b[k];
        value += w * all[s].value.value();
        explained += w * r[k];
        weights.push(Weight {
            sample: s,
            weight: Qty::new(w),
        });
    }
    Ok(Kriged::Estimate {
        value: Qty::new(value),
        variance: Qty::new(sill * (params.cbb / sill - explained - mu)),
        lagrange: Qty::new(sill * mu),
        weights,
    })
}

fn position(s: &Sample) -> [f64; 3] {
    [s.east_m.value(), s.north_m.value(), s.up_m.value()]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The discretisation points of `support` relative to its centre: (k − ½) size / n − size / 2 along each axis,
/// east outermost and up innermost, as `kt3d` orders them.
fn offsets(support: &BlockSupport) -> Result<Vec<[f64; 3]>, GeostatError> {
    let BlockSupport::Block { size_m, points } = *support else {
        return Ok(vec![[0.0; 3]]);
    };
    let size_m = q3(size_m);
    for (axis, (size, count)) in ["east", "north", "up"]
        .iter()
        .zip(size_m.iter().zip(points))
    {
        if !(size.is_finite() && *size > 0.0) {
            return Err(GeostatError::invalid(
                format!("ok.support.size_m.{axis}"),
                format!("{size} is not a positive, finite size"),
            ));
        }
        if count == 0 {
            return Err(GeostatError::invalid(
                format!("ok.support.points.{axis}"),
                "0 points; at least 1",
            ));
        }
    }
    // Three u32 axis counts can require up to 96 bits before the cap is applied.
    let total = u128::from(points[0]) * u128::from(points[1]) * u128::from(points[2]);
    if total > u128::from(MAX_DISCRETISATION) {
        return Err(GeostatError::invalid(
            "ok.support.points",
            format!("{total} points; at most {MAX_DISCRETISATION}"),
        ));
    }
    let along = |axis: usize| -> Vec<f64> {
        let (size, count) = (size_m[axis], points[axis]);
        (1..=count)
            .map(|k| (f64::from(k) - 0.5) * (size / f64::from(count)) - 0.5 * size)
            .collect()
    };
    let (east, north, up) = (along(0), along(1), along(2));
    let mut out = Vec::new();
    for &e in &east {
        for &n in &north {
            for &u in &up {
                out.push([e, n, u]);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use fmine_claim::SpatialSupport;

    use super::*;
    use crate::model::{Shape, Structure};

    fn set(points: &[([f64; 3], f64)]) -> SampleSet {
        let samples = points
            .iter()
            .map(|&(p, value)| Sample {
                east_m: Qty::new(p[0]),
                north_m: Qty::new(p[1]),
                up_m: Qty::new(p[2]),
                value: Qty::new(value),
                hole: 0,
            })
            .collect();
        SampleSet::new(
            "EPSG:32735",
            SpatialSupport::PointCore,
            vec!["H1".to_string()],
            samples,
        )
        .unwrap()
    }

    fn spherical(nugget: f64, sill: f64, range_m: f64) -> Model {
        Model::new(
            Qty::new(nugget),
            vec![Structure {
                shape: Shape::Spherical,
                sill: Qty::new(sill),
                ranges: Ranges::isotropic(range_m),
                rotation: Rotation::NONE,
            }],
        )
        .unwrap()
    }

    fn search(radius_m: f64, min_samples: usize, max_samples: usize) -> Search {
        Search {
            radii: Ranges::isotropic(radius_m),
            rotation: Rotation::NONE,
            min_samples,
            max_samples,
        }
    }

    fn sph(h: f64) -> f64 {
        if h >= 1.0 {
            0.0
        } else {
            1.0 - h * (1.5 - 0.5 * h * h)
        }
    }

    /// Two samples symmetric about a point take half the weight each. With covariances c₁₂ between them and c₀
    /// to the target, μ = c₀ − (σ² + c₁₂) / 2 and the variance is σ² − c₀ − μ, worked by hand.
    #[test]
    fn test_two_symmetric_samples_give_the_answer_worked_by_hand() {
        let model = spherical(0.2, 0.8, 50.0);
        let ok = OkParams::new(model, search(100.0, 2, 8), BlockSupport::Point).unwrap();
        let samples = set(&[([-10.0, 0.0, 0.0], 1.0), ([10.0, 0.0, 0.0], 3.0)]);
        let Kriged::Estimate {
            value,
            variance,
            lagrange,
            weights,
        } = ordinary(&ok, &samples, crate::l3([0.0, 0.0, 0.0])).unwrap()
        else {
            panic!("estimated");
        };
        let (total, c12, c0) = (1.0, 0.8 * sph(20.0 / 50.0), 0.8 * sph(10.0 / 50.0));
        let mu = c0 - (total + c12) / 2.0;
        assert!((value.value() - 2.0).abs() < 1e-12, "{value:?}");
        assert!(
            (lagrange.value() - mu).abs() < 1e-12,
            "{lagrange:?} vs {mu}"
        );
        assert!(
            (variance.value() - (total - c0 - mu)).abs() < 1e-12,
            "{variance:?}"
        );
        assert_eq!(weights.iter().map(|w| w.sample).collect::<Vec<_>>(), [0, 1]);
        assert!(
            weights
                .iter()
                .all(|w| (w.weight.value() - 0.5).abs() < 1e-12)
        );
    }

    /// A block's C̄(V, V) is the mean nugget-free covariance over every pair of its points: for a block of two
    /// points 10 m apart, (2 c(0) + 2 c(10 m)) / 4 with c the structure alone, worked by hand.
    #[test]
    fn test_a_block_averages_the_covariance_without_the_nugget() {
        let support = BlockSupport::Block {
            size_m: crate::l3([20.0, 4.0, 4.0]),
            points: [2, 1, 1],
        };
        let ok = OkParams::new(spherical(0.3, 0.7, 40.0), search(100.0, 2, 8), support).unwrap();
        let want = (2.0 * 0.7 + 2.0 * 0.7 * sph(10.0 / 40.0)) / 4.0;
        assert!((ok.block_covariance().value() - want).abs() < 1e-15);
        assert_eq!(ok.offsets, vec![[-5.0, 0.0, 0.0], [5.0, 0.0, 0.0]]);
    }

    #[test]
    fn test_block_point_cap_is_exact_even_when_the_product_exceeds_u64() {
        let params = |points| {
            OkParams::new(
                spherical(0.3, 0.7, 40.0),
                search(100.0, 2, 8),
                BlockSupport::Block {
                    size_m: crate::l3([20.0, 4.0, 4.0]),
                    points,
                },
            )
        };
        let err = params([u32::MAX; 3]).unwrap_err();
        let GeostatError::Invalid { field, detail } = err else {
            panic!("expected invalid block point count: {err}");
        };
        assert_eq!(field, "ok.support.points");
        assert!(
            detail.starts_with("79228162458924105385300197375 points"),
            "{detail}"
        );

        let supported = params([10, 10, 10]).unwrap();
        assert_eq!(supported.offsets.len(), MAX_DISCRETISATION as usize);
    }

    /// Point kriging honours a sample at its own location; one sample in reach leaves a target unestimated; two
    /// samples at one point are refused as singular.
    #[test]
    fn test_a_datum_is_honoured_one_sample_is_unestimated_and_duplicates_are_refused() {
        let ok = OkParams::new(
            spherical(0.1, 0.9, 60.0),
            search(30.0, 1, 8),
            BlockSupport::Point,
        )
        .unwrap();
        let samples = set(&[
            ([0.0, 0.0, 0.0], 2.5),
            ([12.0, 5.0, 0.0], 1.0),
            ([200.0, 0.0, 0.0], 4.0),
        ]);
        let Kriged::Estimate {
            value, variance, ..
        } = ordinary(&ok, &samples, crate::l3([0.0, 0.0, 0.0])).unwrap()
        else {
            panic!("estimated");
        };
        assert!(
            (value.value() - 2.5).abs() < 1e-12 && variance.value().abs() < 1e-12,
            "{value:?} {variance:?}"
        );
        assert_eq!(
            ordinary(&ok, &samples, crate::l3([200.0, 5.0, 0.0])).unwrap(),
            Kriged::Unestimated { found: 1 }
        );
        let twins = set(&[([0.0, 0.0, 0.0], 1.0), ([0.0, 0.0, 0.0], 2.0)]);
        let err = ordinary(&ok, &twins, crate::l3([5.0, 0.0, 0.0])).unwrap_err();
        assert!(matches!(err, GeostatError::NotObservable { .. }), "{err}");
    }

    /// The neighbourhood is nearest first, and samples at one distance go in sample order: with room for two, a
    /// sample 5 m away is taken, then the first of two samples 10 m straight below and above the target.
    #[test]
    fn test_the_nearest_samples_are_taken_and_ties_go_to_the_lower_index() {
        let ok = OkParams::new(
            spherical(0.1, 0.9, 60.0),
            search(30.0, 2, 2),
            BlockSupport::Point,
        )
        .unwrap();
        let samples = set(&[
            ([0.0, 0.0, -10.0], 1.0),
            ([5.0, 0.0, 0.0], 2.0),
            ([0.0, 0.0, 10.0], 3.0),
        ]);
        let Kriged::Estimate { weights, .. } =
            ordinary(&ok, &samples, crate::l3([0.0; 3])).unwrap()
        else {
            panic!("estimated");
        };
        assert_eq!(weights.iter().map(|w| w.sample).collect::<Vec<_>>(), [1, 0]);
        let flipped = set(&[
            ([0.0, 0.0, 10.0], 3.0),
            ([5.0, 0.0, 0.0], 2.0),
            ([0.0, 0.0, -10.0], 1.0),
        ]);
        let Kriged::Estimate { weights, .. } =
            ordinary(&ok, &flipped, crate::l3([0.0; 3])).unwrap()
        else {
            panic!("estimated");
        };
        assert_eq!(weights.iter().map(|w| w.sample).collect::<Vec<_>>(), [1, 0]);
    }

    /// Each parameter outside its domain, and a target that is not finite, is refused as invalid.
    #[test]
    fn test_parameters_outside_their_domain_are_refused() {
        let model = spherical(0.1, 0.9, 60.0);
        let refused = |s: Search, b: BlockSupport| {
            matches!(
                OkParams::new(model.clone(), s, b),
                Err(GeostatError::Invalid { .. })
            )
        };
        assert!(refused(search(30.0, 0, 8), BlockSupport::Point));
        assert!(refused(search(30.0, 3, 2), BlockSupport::Point));
        assert!(refused(search(30.0, 1, 1), BlockSupport::Point));
        assert!(refused(
            search(30.0, 2, MAX_NEIGHBOURS + 1),
            BlockSupport::Point
        ));
        assert!(refused(search(-1.0, 2, 8), BlockSupport::Point));
        let block = |size_m: [f64; 3], points| BlockSupport::Block {
            size_m: crate::l3(size_m),
            points,
        };
        assert!(refused(
            search(30.0, 2, 8),
            block([10.0, 0.0, 5.0], [2, 2, 2])
        ));
        assert!(refused(
            search(30.0, 2, 8),
            block([10.0, 10.0, 5.0], [2, 0, 2])
        ));
        assert!(refused(
            search(30.0, 2, 8),
            block([10.0, 10.0, 5.0], [11, 10, 10])
        ));
        let none = Model::new(Qty::new(0.0), Vec::new()).unwrap();
        assert!(matches!(
            OkParams::new(none, search(30.0, 2, 8), BlockSupport::Point),
            Err(GeostatError::Invalid { .. })
        ));
        let ok = OkParams::new(model, search(30.0, 2, 8), BlockSupport::Point).unwrap();
        let samples = set(&[([0.0, 0.0, 0.0], 1.0)]);
        assert!(matches!(
            ordinary(&ok, &samples, crate::l3([f64::NAN, 0.0, 0.0])),
            Err(GeostatError::Invalid { .. })
        ));
    }
}
