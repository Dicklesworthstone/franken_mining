# CONTRACT.md — `fmine-geostat`

## 1. Purpose
Strata variography, kriging, conditional simulation and validation (`BD-237`, `BD-238`, `BD-239`, `BD-240`, `BD-298`, `BD-317`, plan §13, WP-16). Drill composites of one domain and one support become sample points on their desurveyed traces. Directional experimental semivariograms are computed over them with lag, angle and bandwidth tolerances. A model is a nugget and up to four nested spherical, exponential or Gaussian structures, each with geometric anisotropy under a GSLIB rotation. It is fitted to the experimental values by weighted least squares: exact non-negative least squares for the nugget and sills, Nelder–Mead over the logarithms of the free ranges. Ordinary kriging of points and discretised blocks to GSLIB `kt3d`'s conventions is the declared estimator `DeclaredOk` (`BD-238`, plan §13.1). Conditional Gaussian simulation on keyed `PhiloxStream`s covers Sequential Gaussian Simulation (SGS) and 3D continuous Turning Bands with Simple Kriging conditioning (`BD-239`), `8×8×8` regenerate-don't-store voxel bricks with `G-STRATA-5` digest verification and `<= 64 B` SMU summaries (`BD-240`), `G-STRATA-11` physical-space sub-cell regularization, and domain-free `"strata_bg"` variance-preserving soft-contact CRN blending (`BD-317`). Validation enforces typed regression vs. RMA slopes, correlation, variance ratio, cut-off grade–tonnage deviations, and the `Estimator::Luc` validity domain (`BD-298`).

- **Crate:** `fmine-geostat`
- **Layer:** K2
- **Subsystem:** Strata
- **LOC budget:** 40,000 planned / 46,000 ceiling
- **Allowed Module Families:** `["cos", "error", "experimental", "fit", "krige", "model", "multisupport", "multivar", "samples", "sim", "spatial_index", "validate", "vecchia"]`

## 2. Inputs
- Desurveyed traces (`fmine_drill::desurvey::Trace`) with each hole's composite set (`fmine_drill::composite::CompositeSet`), a domain code, the support to take (`fmine_claim::SpatialSupport`) and a rule for censored composites (`samples::Censored`: refuse, lower bound, upper bound or midpoint). Or a `samples::SampleSet` built directly: a CRS, one support, the hole names, and points with values.
- For experimental variograms: up to 64 `experimental::Direction`s (azimuth, dip, angle tolerance, horizontal and vertical bandwidths), `experimental::Lags` (count up to 1,000, width, tolerance above 0 and at most the width) and a `Pairs` scope (any pair, pairs within a hole, pairs across holes).
- For a fit: experimental variograms and a `fit::Spec`: whether there is a nugget, the structures (shape, and isotropic or anisotropic ranges each fixed or free from an initial value, under a fixed rotation), and the lag weights (`Pairs`: N, or `PairsOverDistanceSquared`: N / h²).
- For kriging: a `model::Model`, a `krige::Search` (an ellipsoid given as radii and a `setrot` rotation, with the fewest and most samples to take) and a `krige::BlockSupport` (a point, or a block's size and its discretisation points along each axis), then a sample set and a target point.
- Dependencies: `fmine-core` (`det` arithmetic), `fmine-units` (`Qty`, `Length`, `Volume`, `Mass`, `Dry`), `fmine-evidence` (refusals), `fmine-claim` (`SpatialSupport`), `fmine-geom` (`VdbGrid` / `VdbStats` sparse `8×8×8` brick summaries), `fmine-drill` (traces, composites and typed `Degrees`/`Probability`/`RelativeError`/`UnitComponent` markers) and `fmine-numerics` (`cholesky_solve`, for the fit and the kriging system) (`K2 -> S0`, `K2 -> K0`, `K2 -> K1`). Zero external crates. All public physical/geostatistical quantities cross crate boundaries as typed `Qty<U>` wrappers (L-6 `0/0` bare `f64` debt; `Shape::at(h: f64)` keeps its registered dimensionless unit-lag allow row in `registries/l6_allow.toml`).

## 3. Outputs
- `samples::FromComposites`: the sample set (each kept composite at the trace point of its mid-depth, rounded down to the millimetre) and the count of composites left out because they had another support, no value, part of their core unsampled, or censored bounds (counted whether substituted or refused).
- `experimental::ExperimentalSet`: per direction, the lags that hold a pair, each with its index, pair count, mean distance, γ = Σ (z_head − z_tail)² / 2N and the head and tail means; the lag scheme and pair scope; and the number of coincident pairs, which count in no lag.
- `model::Model`: γ and the covariance at any lag vector, and the total sill. `SampleSet::variance` gives the population variance of the values, the usual reference for a total sill.
- `fit::Fit`: the fitted model, the weighted sum of squares it leaves (weights scaled to average 1), the number of lags fitted, the objective evaluations spent and the restarts of the range search.
- `krige::Kriged`: at a target, either the estimate Σλz, the kriging variance C̄(V, V) − Σλc̄ − μ, the Lagrange multiplier μ and each sample's weight, nearest first; or `Unestimated` with the count of samples found. `OkParams::block_covariance` gives C̄(V, V).

## 4. Invariants
- **One support, one CRS (`INV-014`):** a sample set holds one declared support and one CRS by construction. `from_composites` takes only composites of the requested support and counts the rest; traces in two CRSs are refused.
- **Nothing is dropped silently:** every composite of the domain is either a sample or counted as other support, unsampled, partly sampled or censored. A censored composite is refused unless the caller chose a substitution (`experimental::test_composites_of_two_holes_give_the_variograms_worked_by_hand`).
- **The grid search is the pair scan:** the neighbour grid gives the same lags, bit for bit, as a double loop over every pair in index order with every lag tested. Checked on four seeded sets of 1,502 points spread over at least four grid cells per axis, with coincident points within and across holes, under three lag schemes (one with overlapping classes), three pair scopes and four directions including omnidirectional and vertical (`experimental::test_the_grid_search_gives_the_brute_force_lags_bit_for_bit`).
- **Head and tail follow the direction:** the head is the sample ahead along the direction's unit vector. Down two vertical holes and across them, γ, head and tail means and pair counts equal values worked by hand. A cross-hole pair 11.3° off horizontal is outside a 10° cone, and counts when omnidirectional.
- **Exact recovery:** a model's own γ at its lags is fitted back to that model to 10⁻⁷ relative in nugget, sills and ranges. Shown for a nugget with nested spherical and exponential structures under both weightings, and for a spherical structure rotated 35°/−20°/15° with ranges 240, 120 and 40 m from five directions (`fit::test_a_nested_isotropic_model_is_recovered_from_its_own_variogram`, `fit::test_a_rotated_anisotropic_model_is_recovered_from_five_directions`).
- **The sills are the non-negative least-squares optimum:** for the ranges found, the nugget and sills are the best of the unconstrained solutions over every subset of the coefficients that come out positive, and all zero. A variogram whose unconstrained nugget is negative is fitted with the nugget at 0; there the residuals are orthogonal to the sill's column and their weighted sum is negative, the KKT conditions (`fit::test_a_negative_nugget_is_held_at_zero_where_the_kkt_conditions_hold`).
- **A noisy fit is the oracle's optimum:** on 40 lags of a spherical model with ±0.04 noise, under both weightings, the objective, nugget and sill equal an independent closed-form two-coefficient solve at the fitted range to 10⁻⁹. No range on a grid from 1 m to 1,000 m at 0.05% steps fits better, and a 10⁻⁶ relative step either way does not improve it (`fit::test_a_noisy_fit_is_the_global_least_squares_optimum_an_oracle_finds`).
- **What the lags cannot determine is refused:** a free range of an anisotropic structure that the directions do not separate from its other free ranges (the columns (e_a·u)² of the free axes must have full rank), fewer lags than parameters, and a fitted range at the edge of the search on a structure with a positive sill (`fit::test_a_minor_range_no_direction_sees_is_refused_and_fits_once_fixed`, `fit::test_fits_the_lags_cannot_support_are_refused`).
- **Models are valid:** sills and nugget are finite and non-negative, ranges positive and finite, angles finite. A nested anisotropic model's covariance matrix over scattered points is positive definite (`model::tests::test_a_nested_anisotropic_covariance_is_positive_definite`).
- **Shapes and rotations:** spherical 1.5h − 0.5h³, exponential 1 − exp(−3h) and Gaussian 1 − exp(−3h²) by practical range; rotations follow GSLIB `setrot` (`model::tests::test_structures_take_their_textbook_values`, `model::tests::test_rotations_follow_gslib_setrot`, `model::tests::test_each_range_lies_on_its_axis_for_any_rotation`). The spherical and exponential shapes are GSLIB `cova3`'s. The Gaussian covariance in `cova3`, as pygslib distributes it, is exp(−(3h/a)²), which is this crate's Gaussian with every range divided by √3 (checked against `kt3d` below).
- **`DeclaredOk` reproduces `kt3d`:** over 155 estimates and 17 unestimated targets in six cases, kriging takes `kt3d`'s neighbourhood sample for sample and in order, leaves the same targets unestimated with the same counts, and matches its estimates and kriging variances within 10⁻⁶ relative (worst 1.5 × 10⁻¹⁰ and 1.1 × 10⁻¹⁰), weights within 10⁻⁶ (worst 6.8 × 10⁻¹¹) and μ within 10⁻⁶ of the sill. The cases are points and 4×4×2 and 3×3×3 blocks, a nugget with nested spherical, exponential and Gaussian structures each rotated, rotated anisotropic searches, sparse data, and targets on samples (`krige::test_declared_ok_reproduces_kt3d_ordinary_kriging`). The gaps come from `kt3d`'s `setrot`, which truncates π to 3.141592654: against a scratch build of `kt3d` with π to full precision, the worst errors are 1.7 × 10⁻¹⁵ on estimates, 1.2 × 10⁻¹⁵ on variances and 1.2 × 10⁻¹⁵ on weights.
- **Kriging known answers:** two samples symmetric about a point take half the weight each, with μ and the variance worked by hand; a block's C̄(V, V) is the nugget-free covariance averaged over its points; point kriging returns a datum at its location with zero variance; the nearest samples are taken, and samples at one distance go in sample order (`krige::tests::test_two_symmetric_samples_give_the_answer_worked_by_hand`, `krige::tests::test_a_block_averages_the_covariance_without_the_nugget`, `krige::tests::test_a_datum_is_honoured_one_sample_is_unestimated_and_duplicates_are_refused`, `krige::tests::test_the_nearest_samples_are_taken_and_ties_go_to_the_lower_index`).

## 5. Refusals
- `GeostatError::Invalid` → `FMINE-REF-109`: an empty CRS or domain, no holes, a hole named twice, a sample of a hole not named, a non-finite coordinate or value, more samples than `MAX_SAMPLES`; lags or directions outside their domains, no directions or more than 64, points spread over more than 10⁹ times the farthest lag; a model parameter outside its domain or more than four structures; a fit with no nugget and no structures, a fixed or initial range that is not positive and finite, an initial free range outside the search, a lag with no pairs or a non-finite or negative value, or an anisotropic structure fitted to an omnidirectional variogram; kriging under a model with no sill, a search radius that is not positive and finite, `min_samples` 0, `max_samples` below `min_samples` or 2 or above `MAX_NEIGHBOURS` (256), a block size that is not positive and finite, a discretisation with an axis of no points or more than `MAX_DISCRETISATION` (1,000) points, or a target that is not finite (`krige::tests::test_parameters_outside_their_domain_are_refused`).
- `GeostatError::CrsMismatch` → `FMINE-REF-106`: traces in more than one CRS.
- `GeostatError::NotObservable` → `FMINE-REF-202`: a censored composite under `Censored::Refuse`; a fit with no lags or fewer lags than parameters, a free range the directions do not determine, or a range that runs to the edge of the search; a kriging neighbourhood whose covariance matrix is singular, as two samples at one point make it (`kt3d` finds the same matrix singular).
- `GeostatError::NoConvergence` → `FMINE-REF-207`: the range search spent `MAX_EVALUATIONS` (200,000) objective evaluations, or was still improving after 20 restarts, or Simple Kriging inside SGS produced a variance below numerical tolerance (`error::tests::test_each_error_names_its_registered_refusal`).
- `GeostatError::NonAdditiveAverage` → `FMINE-REF-103`: `G-STRATA-11` refusal of sub-cell averaging across supports in `NormalScore`, `Ilr`, `Maf` or `Ppmt` space prior to back-transformation (`sim::test_g_strata_11_refuses_transformed_space_averaging_and_proves_jensen_gap`).
- `GeostatError::OutsideValidity` → `FMINE-REF-203`: `Estimator::Luc` requested outside its `LucValidityDomain` (`validate::test_luc_validity_domain_enforces_all_four_e353_guards`).
- `GeostatError::DigestMismatch` → `FMINE-REF-505`: `G-STRATA-5` refusal when a regenerated `8×8×8` brick fails canonical `FMNEBRCK` digest verification (`sim::test_brick_regeneration_is_bitwise_identical_continuous_across_faces_and_enforces_g_strata_5`).
- `GeostatError::ConservationFailure` → `FMINE-REF-101`: `G-STRATA-11` / `INV-005` refusal when LUC panel mass/metal conservation or multi-element physical-space regularization closure drifts beyond tolerance (`cos_and_multivar::test_g_strata_11_multielement_regularization_and_refusals`).

## 6. Determinism class
`BitwisePortable` (plan §29.2): IEEE-754 `+ − × ÷`, `sqrt` and `floor`, with `exp`, `ln` and `sin_cos` through `fmine_core::det`. Pair sums run in (first sample, second sample) index order, the order of a scan over every pair; the neighbour grid sorts its candidates into that order. The fit's subsets, Nelder–Mead steps and restarts run in a fixed order, and its sorts are stable under `total_cmp`. Kriging sorts its neighbourhood by scaled distance and then sample index, fills the covariance matrix in index order and solves it by `cholesky_solve`.

## 7. Evidence class of outputs
Not applicable: no Claims are emitted, so no `EvidenceClass` or `KnowledgeState` is assigned. A fitted model is a derived description of the samples given; it is not a resource estimate and carries no QP acceptance.

## 8. Validity domain
- Coordinates in metres in a projected CRS. The CRS is carried and compared, not converted; samples in a geographic CRS would give distances in degrees.
- One domain at a time, under the intrinsic hypothesis: γ depends on the lag alone within the domain. Nothing tests stationarity, detrends or declusters.
- Samples sit at composite mid-depths; a composite's value is taken at a point. Censored values are substituted by the caller's chosen rule or refused; no censored-data likelihood is used.
- The fit treats each direction's lags as lying exactly along its unit vector, at the lag's mean distance; the angle cone and bandwidths are not modelled. Rotations are fixed by the caller, not fitted.
- Free ranges are searched between a thousandth of the shortest lag and a thousand times the longest.
- Kriging is ordinary kriging only, under `kt3d`'s conventions: a target needs at least `min_samples` and at least two samples; point support takes the full sill at the zero lag, so it honours data; block averages leave out the nugget. Where `DeclaredOk` and `kt3d` differ: `kt3d`'s `cova3` treats a lag below about 10⁻⁵ m (scaled by the first structure's anisotropy) as zero, and `DeclaredOk` only an exact zero; where a sample lies between about 10⁻⁵ m and 1 mm from a block's discretisation point, `kt3d` subtracts the nugget a second time (`cova3` has already left it out there); and on the search ellipsoid's surface, rounding can put a sample on either side. The parity fixture keeps clear of all three.

## 9. Oracles
- Experimental variograms: a brute-force double loop over every pair, written in the test with every lag tested and no candidate pruning; two vertical holes composited by `fmine_drill::composite` and desurveyed by `fmine_drill::desurvey`, with γ, head and tail means and pair counts worked by hand.
- Fit: models evaluated at their own lags (exact recovery); a closed-form solve of the four candidate supports of a nugget and one sill, written in the test, scanned over the range; the KKT conditions computed in the test from the fitted model.
- Models: textbook values of each shape, GSLIB `setrot` matrices, ranges reached on each axis, and a Cholesky factorization of a nested covariance matrix.
- Kriging: GSLIB `kt3d` as pygslib distributes it (commit c26c3bf), compiled in double precision outside the workspace by `scripts/oracle/kt3d_ok/assemble.py`. Its answers are `fixtures/fmine-geostat/kt3d_ok.txt`, with capture record. The script also checks that `kt3d`'s neighbourhood equals a brute-force search at every target. Known answers worked by hand for two samples and a two-point block.
- Kriging mutants: a nugget in the block variance, a neighbourhood taken in sample order rather than by distance, and a search that ignores its rotation each fail the `kt3d` test.
- Planted mutants: dropping the positivity test in the NNLS, ignoring the 1/h² weights, skipping the identifiability check and skipping the edge check each fail a fit test; skipping the cells below in the neighbour search, not sorting the neighbours, swapping head and tail and narrowing the candidate lags each fail an experimental test. Removing Nelder–Mead's expansion step passes: it slows the search and leaves the answers.

## 10. Known gaps
- Change-of-support parity estimators (`cos`: exact Hermite Discrete Gaussian Model DGM with Cartier's relation verification, analytical Uniform Conditioning UC, and Localized UC LUC with mandatory `E029` `ConditionalBiasCertificate`, `NB-21.2`) and multivariate compositional/spatial decorrelators (`multivar`: Aitchison ILR with Helmert/SBP contrasts and censored detection policies, Switzer–Green MAF simultaneous lag-0/lag-h₀ diagonalization, Barnett–Deutsch PPMT with seeded Philox pursuit and invertible ledger, and `G-STRATA-11` multi-element Gauss–Legendre physical-space regularization, `NB-21.2`) are implemented alongside `sim`, `multisupport`, and `validate`. Localizing LUC onto multi-panel full-deposit block grids with empirical variogram-derived cross-panel correlations remains a higher-layer workflow concern.
- Kriging offers `DeclaredOk` (ordinary kriging, both brute-force `ordinary` and `O(log N)` whitened-metric Morton/Ball-Tree `ordinary_indexed` with `kt3d` octant caps, per-hole caps, and canonical tie-breaking via `spatial_index`, `NB-21.1`) and point `simple_krige`, alongside maximin-ordered Vecchia DAG sparse precision Cholesky (`vecchia::VecchiaFactor`, `NB-21.1`); drift, external drift, cross-validation and indicator kriging (`kt3d`'s other options) are not yet implemented.
- `GATE-STRATA-G2`'s 64-core throughput target (`10⁷` blocks × `100` realizations `≤ 3.3 min`) is not yet benchmarked on target hardware; the brick regeneration engine establishes bitwise reproducibility, face continuity, `G-STRATA-5` digest verification, and sparse `VdbGrid<SmuSummary>` leaf-aligned storage (`SparseBrickSummaryGrid`, `<= 64 B/block` including leaf bitmask and tree overhead).
- Plan §13.1 calls `DeclaredOk`'s parity bit for bit. What is shown is agreement to rounding (10⁻¹⁰ against `kt3d` as distributed, 10⁻¹⁵ against a full-precision-π build), within GATE-STRATA-G1's 10⁻⁶ threshold: the system is solved by Cholesky where `kt3d` uses Gaussian elimination, so the bits differ.
- The `kt3d` fixture was captured by the agent that wrote the code under test, on one machine, from a GSLIB port (pygslib) rather than the original GSLIB distribution, which is sold through Statios. Whether the original `cova3` writes the Gaussian as pygslib's does is not verified.
- GATE-STRATA-G1 also asks for desurvey within 1 mm per 1,000 m and identical composite intervals against a reference; those are `fmine-drill`'s, and this crate does not test them. Desurvey is verified against `wellpathpy 0.5.2` (`fmine-drill`'s `desurvey_wellpathpy` test, `fixtures/fmine-drill/wellpathpy_desurvey.txt`). Composite intervals are verified against a pinned clean-room exact-rational Python `fractions.Fraction` reference (`xtask`'s `drill_composite_oracle` test, `fixtures/fmine-drill/composite_intervals.json`, `scripts/oracle/drill_composite_oracle.py`, covering 8 scenarios / 41 composites + 1 dropped piece). Third-party open compositors (`pygslib.__composite1dh` and `dhcomp 0.4.7`) are not domain-run aware with declared residual rules (`Keep`/`MergeBelow`/`DropBelow`/`Distribute`), so the independent clean-room rational reference is used and documented in `docs/delivery/GATE-STRATA-G1.md`.
- No declustering, trend removal, indicator or cross variograms, or robust estimators (Cressie–Hawkins, madogram).
- The range search is local, restarted from its own best point. On the noisy oracle case it finds the global optimum; nothing guarantees that for multi-structure models with several local optima. Fitted ranges carry no uncertainty.
- Shapes are spherical, exponential and Gaussian only: no power, hole-effect or cubic models, and no zonal anisotropy.
- The fit weights are N and N/h²; Cressie's weights, which use the model's own γ, are not offered.

## 11. Public API
- Root typed unit markers & re-exports (`fmine_units::{Dry, Length, Mass, Qty, Volume}`, `fmine_drill::{Degrees, Probability, RelativeError, UnitComponent}`, plus `SampleValue`, `Variance`, `UnitSemivariance`, `KrigingWeight`, `RangeReachFactor`, `FitObjective`, `DryBulkDensity`, `ContainedMetal`, `TailPower`, `NormalScoreUnit`, `Correlation`, `VarianceRatio`, `KrigingEfficiency`, `SlopeUnit`, `WhitenedDistance`, `LogLikelihood`, `KlDivergence`, `PrecisionEntry`, `HermiteCoeff`, `SupportChangeFactor`, `IlrCoordinate`, `MafFactor`, `PpmtIndex`, `Autocorrelation`, `MatrixEntry`)
- `GeostatError` (`error::GeostatError`)
- `cos::{MAX_HERMITE_ORDER, MAX_QUADRATURE_NODES, HermiteAnamorphosis, DgmChangeOfSupport, block_dispersion_covariance, UcCutoffRow, UcPanelInput, UcPanelResult, uniform_conditioning, LucSmuRankInput, LucDiagnosticInput, ConditionalBiasCertificate, LucSmuEstimate, LucPanelResult, localize_uc}`
- `multivar::{MAX_MULTIVAR_DIM, MAX_PPMT_ITERATIONS, MAX_PPMT_DIRECTIONS, LaggedSamplePair, SubCellQuadraturePoint, SbpSign, CensoredDetectionPolicy, IlrTransform, MafTransform, PpmtConfig, PpmtStepRecord, PpmtTransform, MultiElementSubCell, MultiElementRegularizedBlock, gauss_legendre_subcell_volumes, regularize_multielement_subcells, back_transform_ilr_and_regularize, back_transform_maf_and_regularize, back_transform_ppmt_and_regularize}`
- `samples::{MAX_SAMPLES, Sample, SampleSet, Censored, FromComposites, from_composites}`
- `experimental::{MAX_LAGS, MAX_DIRECTIONS, Direction, Lags, Pairs, Lag, Experimental, ExperimentalSet, experimental}`
- `model::{MAX_STRUCTURES, Shape, Rotation, Ranges, Structure, Model}`
- `fit::{MAX_EVALUATIONS, RANGE_REACH, Weights, Range, RangeSpec, StructureSpec, Spec, Fit, fit}`
- `krige::{MAX_NEIGHBOURS, MAX_DISCRETISATION, Search, BlockSupport, OkParams, Weight, Kriged, ordinary}`
- `multisupport::{QuadratureOrder, ObservationSupport, ObservationSource, MultiSupportObservation, BiasMode, MultiSupportParams, MultiSupportWeight, MultiSupportKriged, support_covariance, multisupport_krige}`
- `sim::{BRICK_EDGE, BRICK_NODES, MAX_TURNING_BANDS_LINES, MAX_BRICK_COORD, STRATA_BG_PARTITION_NAME, strata_bg_partition, background_rng_key, NormalScore, OriginalValue, GaussianMean, SignedDistanceM, TransitionWidthM, CrossCorrelation, TailModel, NormalScoreTransform, ValueSpace, SubCellNode, TransformedSubCell, RegularizedBlock, regularize_subcells, back_transform_and_regularize, ConditioningPoint, SkParams, SkResult, simple_krige, SgsConfig, SgsResult, sgs_simulate, TurningBandsConfig, TurningBandsField, TurningBandsResult, turning_bands_simulate, BrickCoord, BrickGridSpec, RegeneratedBrick, BrickRegenSpec, regenerate_brick, verify_brick_regeneration, brick_merkle_root, SmuSummary, SmuSummaryMeta, summarize_smu_ensemble, SparseBrickSummaryGrid, VdbStats, SoftContactSpec, blend_soft_contact, blend_soft_contact_fields}`
- `validate::{SlopeScalar, GradeCutoff, DistanceM, RegressionSlope, RmaSlope, TypedSlope, RegressionSlopeThreshold, check_slope_against_regression_threshold, ValidationPair, CutoffDeviation, ValidationStats, ValidationPolicy, ValidationFailureReason, ValidationVerdict, EstimatorKind, LucValidityDomain, LucDomainMetrics, LucViolation, ValidityVerdict}`

## 12. Proof obligations
- `BD-237` (variography, `tests/experimental.rs`, `tests/fit.rs`, `src/model.rs`):
  - `experimental::test_the_grid_search_gives_the_brute_force_lags_bit_for_bit`
  - `experimental::test_composites_of_two_holes_give_the_variograms_worked_by_hand`
  - `fit::test_a_nested_isotropic_model_is_recovered_from_its_own_variogram`
  - `fit::test_a_rotated_anisotropic_model_is_recovered_from_five_directions`
  - `fit::test_a_minor_range_no_direction_sees_is_refused_and_fits_once_fixed`
  - `fit::test_a_noisy_fit_is_the_global_least_squares_optimum_an_oracle_finds`
  - `fit::test_a_negative_nugget_is_held_at_zero_where_the_kkt_conditions_hold`
  - `fit::test_fits_the_lags_cannot_support_are_refused`
  - `model::tests::test_a_nested_anisotropic_covariance_is_positive_definite`
- `BD-238` (`DeclaredOk`, `tests/krige.rs`, `src/krige.rs`):
  - `krige::test_declared_ok_reproduces_kt3d_ordinary_kriging`
  - `krige::test_the_fixture_is_the_recorded_capture`
  - `krige::tests::test_two_symmetric_samples_give_the_answer_worked_by_hand`
  - `krige::tests::test_a_block_averages_the_covariance_without_the_nugget`
  - `krige::tests::test_a_datum_is_honoured_one_sample_is_unestimated_and_duplicates_are_refused`
  - `krige::tests::test_the_nearest_samples_are_taken_and_ties_go_to_the_lower_index`
  - `krige::tests::test_parameters_outside_their_domain_are_refused`
- `BD-239`, `BD-240`, `BD-317` (simulation, bricks, regularization, soft-contact CRN, `tests/sim.rs`):
  - `sim::test_normal_score_roundtrip_monotone_and_tails`
  - `sim::test_g_strata_11_refuses_transformed_space_averaging_and_proves_jensen_gap`
  - `sim::test_sgs_honours_hard_data_and_converges_to_sk_moments`
  - `sim::test_turning_bands_reproduces_spherical_exponential_gaussian_anisotropic_covariances`
  - `sim::test_turning_bands_conditional_honours_data_and_matches_sk_moments`
  - `sim::test_brick_regeneration_is_bitwise_identical_continuous_across_faces_and_enforces_g_strata_5`
  - `sim::test_bitwise_portable_golden_digests_sgs_turning_bands_and_bricks`
  - `sim::test_vdb_sparse_brick_summary_grid_leaf_alignment_budget_and_g_strata_5`
  - `sim::test_soft_contact_preserves_unit_variance_and_bd317_5m_shift_correlation_ge_090`
  - `sim::test_simulation_refusals_cover_domain_and_singularity`
  - `sim::test_bitwise_portable_golden_digests_sgs_turning_bands_and_bricks`
- `BD-298` (typed slope & `Estimator::Luc` validity domain, `tests/validate.rs`, `src/validate.rs` doctests):
  - `validate::test_rma_vs_regression_comparison_is_refused`
  - `validate::test_gb11_conditional_bias_and_abzalov_rma_identity`
  - `validate::test_e358_1x1m_synthetic_case_is_flagged_inadequate_despite_high_slope`
  - `validate::test_gb11_flip_passes_when_all_criteria_hold`
  - `validate::test_luc_validity_domain_enforces_all_four_e353_guards`
  - `validate::test_validation_refuses_degenerate_and_invalid_inputs`
- `BD-316` (heteroscedastic multi-support DD + BH kriging, `tests/multisupport.rs`):
  - `multisupport::test_gauss_legendre_segment_covariance_matches_analytical_exponential_integral`
  - `multisupport::test_joint_dd_bh_kriging_passes_exact_synthetic_mass_conservation`
  - `multisupport::test_heteroscedastic_error_downweights_noisy_blasthole_and_filter_eliminates_bh_bias`
  - `multisupport::test_multisupport_refuses_non_identifiable_bh_only_bias_and_invalid_inputs`
- `NB-21.1` / `NB-21.2` / `NB-21.3` (anisotropic ball-tree, Vecchia sparse precision, Hermite DGM/UC/LUC + E029, ILR/MAF/PPMT + `G-STRATA-11`, `tests/spatial_index_and_vecchia.rs`, `tests/cos_and_multivar.rs`, `tests/strata_scalability_and_vecchia.rs`):
  - `strata_scalability_and_vecchia::nb21_3_ball_tree_1000_rotated_20_to_1_targets_bit_identical_parity`
  - `strata_scalability_and_vecchia::nb21_3_ball_tree_50000_samples_parity_and_speedup_benchmark`
  - `strata_scalability_and_vecchia::nb21_3_vecchia_1024_3d_grid_exact_dense_cholesky_kl_and_marginal_bounds`
  - `cos_and_multivar::test_hermite_dgm_gaussian_and_lognormal_cartier_and_refusals`
  - `cos_and_multivar::test_uc_exact_analytic_gaussian_and_lognormal_recovery_le_1e6`
  - `cos_and_multivar::test_luc_mass_metal_conservation_and_e029_conditional_bias_certificate`
  - `cos_and_multivar::test_aitchison_ilr_helmert_sbp_and_censored_negative_controls`
  - `cos_and_multivar::test_switzer_green_maf_simultaneous_diagonalization_and_permutation_invariance`
  - `cos_and_multivar::test_ppmt_gaussianity_improvement_invertibility_and_permutation_invariance`
  - `cos_and_multivar::test_g_strata_11_multielement_regularization_and_refusals`
