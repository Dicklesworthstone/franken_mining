# CONTRACT.md — `fmine-infer`

## 1. Purpose
Lodestar Bayesian inference engine (`BD-232`, `BD-233`, plan §11.4, §27.3, §28.3, §39, `FD-FJ-00`, `PO-TOUCH-4`, `PO-LODE-1..6`, `GATE-LODE-P6`). Provides:
- a `BitwisePortable` No-U-Turn Sampler (NUTS, Hoffman & Gelman 2014 + Betancourt 2017 multinomial trajectory sampling) with dual-averaging step-size adaptation, Stan 3-stage windowed diagonal mass-matrix adaptation, smooth parameter bijectors with exact log-abs-det-Jacobians, reverse-mode automatic differentiation (`Tape` / `Var`) verified against pinned `frankenjax@fa93fb77` (`fj-core`, `fj-lax`, `fj-ad`) gradient fixtures, and fail-closed Vehtari et al. (2021) rank-normalized split-$\hat{R}$, Bulk ESS, Tail ESS, and E-BFMI publication certificates (`RhatEssCertificate`);
- 2D Lindgren–Rue–Lindström (2011) SPDE–Matérn($\nu = 1$) GMRF precision operators (`spde`), exact FEM dual-cell mass lumping and Neumann stiffness stencils, direct supernodal AMD LDLᵀ factorization (`fmine-numerics::sparse::direct::SymbolicLdlt` with symbolic reuse), $O(N)$ matrix-free Jacobi-PCG up to $10^6+$ nodes (`GATE-LODE-P6`), and exact Papandreou–Yuille Perturb-and-Map GMRF samplers;
- thinned marked Cox point-process Laplace/INLA-lite mode solver with `LaplaceCertificate` (`PO-LODE-4`), NUTS district fallback (`fit_cox_nuts`), mineral-systems noisy-AND prior with limiting-ingredient attribution, spliced lognormal–GPD heavy-tailed marks (`GB-05`), `A0..A4` absence thinning with `GATE-LODE-P4` Manski bounds, polygon decision queries (`PO-LODE-2`, `PO-LODE-3`, `GB-03`, `GATE-LODE-P6`), and typed `SearchMode::Cox` vs `SearchMode::SingleTarget` negative-drilling updates (`PO-LODE-6`, `GB-02`).

- **Crate:** `fmine-infer`
- **Layer:** E
- **Subsystem:** Lodestar
- **LOC budget:** 24,000 planned / 28,000 ceiling
- **Allowed Module Families:** `["ad", "bijector", "diagnostics", "nuts", "spde", "cox"]`

## 2. Inputs
- Differentiable unconstrained target log-densities implementing [`LogDensity`] (via [`TapeLogDensity`] or analytic gradients).
- [`NutsConfig`] (deterministic `seed_root`, warmup/draw counts, `target_accept`, `max_treedepth`, `max_delta_h`, optional fixed step size, [`DiagnosticThresholds`]) and initial chain coordinates (`>= 2` chains).
- Smooth [`Bijector`] specifications (`Identity`, `Positive`, `UnitInterval`, `LowerBounded`, `Bounded`) with finite [`Real`] coordinates.
- Planar CRS-checked [`RegularMesh2D`], [`SpdeParams`] (range $\rho > 0$, marginal SD $\sigma > 0$), [`MineralSystemsPrior`], per-node [`NodeObservation`] (`cumulative_hazard`, `CoverageConfidence`, `manski_era_pi_max`, `observed_deposits`), [`Polygon2D`], [`GradeTonnageMarkModel`] / [`EconomicMarkFilter`], and [`NegativeDrillSpec`].
- Dependencies: `fmine-core`, `fmine-crs`, `fmine-evidence`, `fmine-units`, `fmine-numerics`, `fmine-explore` (`E -> K1/K0/S0`; zero external crates in workspace closure per `FD-FJ-00` fallback; `frankenjax@fa93fb77` `fj-ad` verified out-of-band as a `GATE-ORACLE-01` gradient parity oracle).

## 3. Outputs
- [`NutsResult`] carrying unconstrained posterior draws (`chains[chain][draw][param]`), per-chain [`ChainRuntimeStats`] (adapted step size, divergences, max-treedepth hits, acceptance probability, Hamiltonian energies), and [`RhatEssCertificate`].
- [`RhatEssCertificate`] reporting per-parameter posterior summaries (`mean`, `sd`, `q05`, `q50`, `q95`), rank-normalized bulk and folded split-$\hat{R}$, Bulk ESS, Tail ESS, raw ESS, MCSE, per-chain E-BFMI, and a [`DiagnosticVerdict`] (`Certified` or `Refused(Vec<DiagnosticFailure>)`).
- [`CoxLaplaceFit`] and [`LaplaceCertificate`] (`LPCE` v1 digest, `grad_inf_norm`, Sylvester `ldlt_inertia`, analytic SPD lower bound, `all_pivots_positive`).
- [`PolygonDecisionReport`] (`PGQR` v1 digest, exact observed/undiscovered/total expectations, `GB-03` posterior $P(N \ge 1)$ with expectation outside exponential, Manski bounds, limiting ingredient, optional compound Cox contained-metal summary).
- [`SearchUpdate`] (`SRCH` v1 digest, `before`/`after`, `mass_moved_elsewhere`, posterior detection weights).

## 4. Invariants
- `PO-TOUCH-4`: `RhatEssCertificate::require_certified()` refuses publication (`FMINE-REF-207`) whenever any parameter has rank-normalized split-$\hat{R} > 1.01$, Bulk or Tail ESS below threshold, constant/degenerate draws, post-warmup divergences above limit, or per-chain E-BFMI below threshold.
- `PO-LODE-1`: Adding effort with no discoveries never increases undiscovered intensity at added-effort cells or total expected undiscovered count.
- `PO-LODE-2`: $E[N_{\text{obs}}(A)] + E[N_{\text{undisc}}(A)] = E[N(A)]$ within `< 1e-12` relative.
- `PO-LODE-3`: Polygon-integrated counts converge under mesh refinement within `< 2%` (exact for constant fields on axis-aligned boxes).
- `PO-LODE-4`: For fixed $(\theta, q)$, the SPDE–Cox latent posterior is strictly log-concave ($H(w) = Q + \text{diag}(d) \succeq \tau^2 \kappa^4 a_{\min} I \succ 0$); `LaplaceCertificate::require_certified` enforces $\|\nabla\|_\infty < \text{tol}$ and all LDLᵀ pivots $> 0$.
- `PO-LODE-6`: `SearchMode::SingleTarget` satisfies exact Koopman update $p'_i = p_i(1 - D_i)/(1 - \sum p_j D_j)$ and conserves total mass; `SearchMode::Cox` moves identically `0.0` mass elsewhere; detection probability $d_h = 1$ is refused.
- `G-CRS-1`: Geographic `Epsg4326` or mismatched CRS between mesh and polygon refuses with `FMINE-REF-106`.
- `INV-010`: Same `seed_root`, inputs, and config produce bitwise-identical outputs on the same ISA (`BitwisePortable` for `ad`/`bijector`/`diagnostics`/`nuts`; `DeterministicPerIsa` for `spde`/`cox` due to `fmine-numerics::sparse` FMA).
- `L-6`: Zero bare `f64` parameters, return types, or public struct/enum fields across the crate (`0/0` in `xtask check-claims`); all public physical and dimensionless scalars use typed `Qty<...>` markers (`Length`, `Mass`, `Area`, `InverseLength`, `Precision`, `Probability`, `AreaFraction`, `Hazard`, `Intensity`, `ExpectedCount`, `ContainedMetal`, `GradeValue`, `Rhat`, `Ess`, `Ebfmi`, `Tolerance`, `Scalar`).
- `GATE-ORACLE-01`: `fixtures/fmine-infer/fj_ad_gradients.txt` is captured directly from pinned `frankenjax@fa93fb77` (`fj-core`, `fj-lax`, `fj-ad`) with a 9-field `.capture.toml` record and verified against `fmine-infer::ad::Tape`.

## 5. Refusals
- `FMINE-REF-106` (exit 3): geographic/unregistered CRS or CRS mismatch between mesh and query polygon (`G-CRS-1`).
- `FMINE-REF-109` (exit 3): `< 2` chains, `< 4` post-warmup draws, mismatched dimensions, non-finite inputs/initial densities/gradients, invalid `NutsConfig`/`DiagnosticThresholds`/`LaplaceConfig`/`SpdeParams`/`SplicedLognormalGpd`, `GATE-LODE-P4` failure when enforced (`digitized_effort_fraction < 0.60`), `hole_detection_prob >= 1.0`, or `observed_deposits > 0` with zero detection hazard and no `A4` unrecorded effort.
- `FMINE-REF-207` (exit 3): non-finite reverse-mode AD evaluation/adjoint, bijector overflow, `RhatEssCertificate::require_certified()` failure, non-converged Newton/PCG solve, or non-SPD LDLᵀ inertia (`PO-LODE-4`).
- `FMINE-REF-505` (exit 8): malformed or tampered `fj-ad` oracle parity fixture.

## 6. Determinism class
- `src/lib.rs`, `src/ad.rs`, `src/bijector.rs`, `src/diagnostics.rs`, `src/nuts.rs`: `BitwisePortable` (all transcendentals routed through `fmine_core::det::{exp, ln, tanh, sqrt, sin_cos, norm_ppf}`, all randomness through `fmine_core::rand::PhiloxStream`, fixed-order loops, zero `HashMap`/`HashSet`).
- `src/spde.rs`, `src/cox.rs`: `DeterministicPerIsa` (all transcendentals via `fmine_core::det` and RNG via `PhiloxStream`; delegates direct sparse LDLᵀ to `fmine_numerics::sparse::direct`, which declares `DeterministicPerIsa`).

## 7. Evidence class of outputs
- Posterior summaries and certificates are `ModelledUncalibrated` until scored out-of-sample by `fmine-calib` / `fmine-gen::sbc` (`GATE-LODE-P1`, never promoted to `Measured` per `INV-006`). Synthetic conjugate, SPDE, and Cox test recoveries are labelled synthetic.

## 8. Validity domain
- Smooth, continuously differentiable log-densities on $\mathbb{R}^d$ ($d \ge 1$) with finite initial density and gradient. Discrete latent variables must be marginalized analytically before NUTS. Strongly multimodal targets that trap separate chains are detected and refused by `RhatEssCertificate` ($\hat{R} > 1.01$).
- Stationary 2D Matérn($\nu = 1$) SPDE–GMRF on planar metric grids (`nx >= 2`, `ny >= 2`, `n_nodes <= 4_000_000`) with homogeneous Neumann boundaries; valid interior covariance approximation requires `range_m >= 2 * max(hx, hy)` and boundary buffer `>= range_m`.

## 9. Oracles
- `fixtures/fmine-infer/fj_ad_gradients.txt` + `fixtures/fmine-infer/fj_ad_gradients.txt.capture.toml`, captured directly from pinned `frankenjax@fa93fb775e1cd73471cd9b2b3e3a014762d1066c` (`fj-core`, `fj-lax`, `fj-ad`) on `nightly-2026-08-31`.
- Closed-form conjugate Bayesian posteriors (1D Normal-Normal, 4D correlated Gaussian, Beta-Binomial via `UnitInterval`, Gamma-Exponential via `Positive`), AR(1) exact autocorrelation time $\tau = (1 + \phi)/(1 - \phi)$, and Simulation-Based Calibration (SBC, Talts et al. 2018).
- Closed-form Lindgren–Rue–Lindström (2011) 2D Matérn($\nu = 1$) interior covariance $C(d) = \sigma^2 (\kappa d) K_1(\kappa d)$, exact Perturb-and-Map empirical covariance vs $H^{-1}$, `DirectLdlt` vs `MatrixFreePcg` differential parity, NUTS vs Laplace mode parity on small grids, exact `GB-01` / `GB-02` / `GB-03` / `GB-05` worked examples, and $10^6$-node `GATE-LODE-P6` scale timing.

## 10. Known gaps
- `frankenjax@fa93fb77` (`FD-FJ-00`) is verified out-of-band as a gradient oracle while FrankenMining maintains its zero-external-dependency offline workspace posture; direct Cargo linkage of `fj-core`/`fj-lax`/`fj-ad` awaits the workspace external-dependency wave (`WP-04`).
- Dense (full-covariance) mass-matrix adaptation, Sequential Monte Carlo (SMC), hyperparameter CCD/grid marginalization across $(\rho, \sigma, \theta_\tau)$, and unstructured nested 2D/3D meshes remain open future slices; synthetic-district SBC (`GATE-LODE-P1`) belongs to `BD-234`.

## 11. Public API
- `ad`: `Real`, `Var`, `Tape`, `LogDensity`, `TapeLogDensity`
- `bijector`: `Bijector`
- `diagnostics`: `DiagnosticThresholds`, `ChainRuntimeStats`, `ParameterDiagnostics`, `DiagnosticFailure`, `DiagnosticVerdict`, `RhatEssCertificate`, `compute_ebfmi`, `compute_parameter_diagnostics`, `certify_chains`
- `nuts`: `NutsConfig`, `NutsResult`, `sample_nuts`
- `spde`: `MAX_MESH_NODES`, `RegularMesh2D`, `Polygon2D`, `SpdeParams`, `PcgStats`, `check_same_crs`, `assemble_k_csr`, `assemble_q_plus_diag_csr`, `apply_k_matrix_free`, `apply_q_matrix_free`, `half_quadratic_form_q`, `diag_q_exact`, `solve_hessian_pcg`, `solve_k_pcg`, `sample_spde_prior_direct`, `sample_spde_prior_with_factor`, `sample_spde_prior_pcg`, `sample_laplace_posterior_with_factor`, `sample_laplace_posterior_pcg`
- `cox`: `GATE_LODE_P4_MIN_DIGITIZED_FRACTION`, `MANSKI_UNKNOWN_AREA_THRESHOLD`, `IngredientProxy`, `MineralSystemsPrior`, `NodeObservation`, `ThinnedCoxModel`, `SplicedLognormalGpd`, `GradeTonnageMarkModel`, `EconomicMarkFilter`, `TierOneDefinition`, `LaplaceBackend`, `LaplaceConfig`, `LaplaceCertificate`, `CoxLaplaceFit` (incl. `log_posterior_at`, `sample_importance_weighted_posterior`, `to_posterior_grid` exporting `K1` `fmine_explore::posterior_grid::SpatialIntensityGrid`), `CoxLatentLogDensity`, `PolygonQueryConfig`, `ContainedMetalSummary`, `PolygonDecisionReport`, `SearchMode`, `DetectionHypothesis`, `NegativeDrillSpec`, `SearchUpdate`, `detection_probability_from_hazard`, `fit_cox_laplace`, `fit_cox_nuts`, `query_polygon`, `apply_negative_drill_update`
- Crate root: `FJ_PIN_REV`, `FJ_ORACLE_FIXTURE_SHA256`, `FjGradOracleRow`, `parse_fj_oracle_fixture`, `verify_fj_oracle_fixture`, `Length`, `Mass`, `Qty`, `Scalar`, `Area`, `InverseLength`, `Precision`, `Probability`, `AreaFraction`, `Hazard`, `Intensity`, `ExpectedCount`, `ContainedMetal`, `GradeValue`, `Rhat`, `Ess`, `Ebfmi`, `Tolerance`

## 12. Proof obligations
- `BD-232` & `PO-TOUCH-4`: conjugate posterior recovery within Monte Carlo error with certified $\hat{R} < 1.01$ and Bulk/Tail ESS $\ge 400$; planted non-convergent/divergent refusal (`FMINE-REF-207`); SBC rank uniformity; AR(1) exact ESS known answer; pinned `frankenjax@fa93fb77` AD gradient parity (`< 1e-13`); bitwise determinism across reruns.
- `BD-233`, `PO-LODE-1..4`, `PO-LODE-6`, `GATE-LODE-P5`, `GATE-LODE-P6`: SPDE–Matérn($\nu = 1$) interior covariance parity against $\sigma^2 (\kappa d) K_1(\kappa d)$; `DirectLdlt` (`Inertia == (n, 0)`) vs `MatrixFreePcg` differential parity (`< 1e-9`) and exact Perturb-and-Map covariance recovery; NUTS district fallback agreement with Laplace mode; `PO-LODE-1` effort-addition monotonicity; `PO-LODE-2` exact `E[N_obs] + E[N_undisc] = E[N]` identity (`< 1e-12`); `PO-LODE-3` mesh refinement invariance (`< 2%`); `PO-LODE-6` & `GB-02` `Cox` vs `SingleTarget` search updates and AF447 check; `GB-01` shallow vs deep-cover thinning; `GB-03` Jensen gap (expectation outside exponential); `GB-05` spliced lognormal–GPD analytic mean recovery; `GATE-LODE-P4` refusal when digitized coverage `< 60%`; and `GATE-LODE-P6` $10^6$-node Laplace fit `< 1 h` + polygon query `< 1 s`.
