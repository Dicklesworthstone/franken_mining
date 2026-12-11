# CONTRACT.md — `fmine-prospect`

## 1. Purpose
Lodestar drill-target and pad/parent/wedge portfolio optimization engine (`BD-315`, plan §11.5(E), §11.7, `PO-LODE-13`, `PO-LODE-15`). Provides:
- two-level Pad → Parent-Collar → Wedge-Daughter tree-matroid submodular drill portfolio optimization under shared pad and parent-collar set-up costs and optional pad/parent cardinality caps (`portfolio`);
- bundle cost-benefit greedy with inner lazy-greedy (CELF) fan selection, pure-gain bundle greedy, and best-singleton / best-parent / best-pad fallbacks (guaranteeing $\ge (1 - 1/e)/2$ of optimum when set-up costs are zero and no matroid caps bind);
- exact Lagrangian pad-activation dual upper bound ($\min_{\lambda \ge 0} L(\lambda)$, equivalent to the fixed-charge tree-knapsack LP relaxation), submodularity spot-checking, and canonical `PRTC` v1 BLAKE3-fingerprinted [`PortfolioCertificate`] (`PO-LODE-15`);
- Fourmile exploration fixtures built from `E656`–`E658` (surface directional fans vs. 2026 Bullion Hill decline vs. 2027 Goldrush MPD underground platform), Wenban 5/8 double-refractory roaster feed vs. Silicified single-refractory roaster/autoclave feed shadow-value VOI split (§11.7, §15.6), and dual-basis (`Public` vs. `Full`) MNPI / NGM transfer-price wall enforcement (`INV-007`, `FMINE-REF-301`, `FMINE-REF-302`).

- **Crate:** `fmine-prospect`
- **Layer:** E
- **Subsystem:** Lodestar
- **LOC budget:** 22,000 planned / 25,000 ceiling
- **Allowed Module Families:** `["portfolio", "fourmile", "pomdp_voi"]`

## 2. Inputs
- [`DrillPortfolioProblem`]: unique validated [`PadSpec`] → [`ParentHoleSpec`] → [`WedgeHoleSpec`] tree with non-negative pad/parent set-up costs (`USD M`), strictly positive incremental wedge costs (`USD M`), optional `max_parents` / `max_wedges` matroid caps, per-target hole detection probabilities $d_{h,k} \in [0, 1)$, [`ProcessingShadowValues`] (`USD/oz` by [`OreFeedClass`]), and normalized [`PosteriorRealization`] target ensemble with `deal_net_share ∈ (0, 1]`.
- Typed budget wrapper [`UsdM`] (no bare `f64` parameters in public functions; `L-6`), deterministic `seed_root`, and [`PortfolioOptimizerConfig`].
- For Fourmile dual-basis workflows: [`LabelRegistry`], [`WallId`], [`VentureId`], and reader [`Confidentiality`] clearance (`fmine-claim`).
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-claim`, `fmine-explore`, `fmine-units` (`E -> K1/S0`, strictly downward per `L-1`, zero `E -> E` coupling with `fmine-infer`).

## 3. Outputs
- [`PortfolioCertificate`]: selected [`PortfolioStrategy`], exact cost decomposition (pad setup, parent setup, wedge incremental), expected coverage value $F(\hat{S})$ and per-[`OreFeedClass`] decomposition, canonical [`ActivatedPad`] tree, [`MarginalGainStep`] trace, exact Lagrangian dual multiplier $\lambda^*$ and global upper bound (`upper_bound_usd_m >= OPT >= expected_value_usd_m`), optimality gap, [`GuaranteedRatioRegime`], submodularity spot-check record, and canonical `PRTC` v1 BLAKE3 `certificate_digest`.
- [`ExactPortfolioOptimum`]: exact brute-force optimum on small pad trees (`<= 20` holes) for `PO-LODE-15` oracle discharge.
- [`FourmileRefractorySplitReport`] and [`FourmileDualBasisProgram`]: comparative roaster-unconstrained vs. roaster-binding drill certificates and `fmine-claim::Claim<f64>` envelopes enforcing `Public` vs. `Full` / NGM transfer-price confidentiality walls.

## 4. Invariants
- `PO-LODE-15`: Under pad, parent-hole, and wedge costs, `PortfolioCertificate::upper_bound_usd_m >= exact_optimum >= expected_value_usd_m`; with zero pad and parent setup costs and no matroid caps, `expected_value_usd_m >= ((1 - 1/e)/2) * exact_optimum`.
- `PO-LODE-13`: Diminishing marginal returns ($\delta_h(B) \le \delta_h(A)$ for $A \subset B$, $h \notin B$) is spot-checked on deterministic Philox-sampled subsets and recorded on every [`PortfolioCertificate`].
- Detection is never 1 (§11.5(D)): every hole detection probability $d_{h,k}$ must satisfy $0 \le d_{h,k} < 1$.
- Cost enters strictly as the budget constraint $\text{cost}(S) \le B$, never subtracted from the monotone coverage objective $F(S)$ (§11.5(E)).
- `INV-007` & §11.7: Dual-basis Fourmile `Full` valuations and the `Full - Public` basis delta carry `Confidentiality::mnpi(wall)` and can never be exported to `Public` or NGM JV-partner clearances without the wall (`FMINE-REF-301`).
- `INV-010`: Bitwise-identical [`PortfolioCertificate`] and `PRTC` v1 digest across repeated runs (`BitwisePortable`).
- `L-6`: Zero bare `f64` parameters, return types, or public struct/enum fields across the crate; all monetary, physical, endowment, and probability fields use `fmine-units::Qty<...>` markers (`xtask check-claims`).

## 5. Refusals
- `FMINE-REF-109` (exit 3): negative/non-finite budget or costs, zero/negative wedge incremental cost, empty pads/parents/wedges or duplicate IDs, `max_parents == Some(0)` or `max_wedges == Some(0)`, detection probability outside `[0, 1)`, invalid posterior realization weights (not summing to 1) or out-of-range `target_idx`/`deal_net_share`, `roaster_binding == true` with `single_refractory_value_per_oz_usd <= double_refractory_value_per_oz_usd`, or calling `solve_exact_brute_force` on `> 20` holes.
- `FMINE-REF-204` (exit 3): missing or invalid `UnknownUnknownAllowance` on [`SequentialVoiProblem`] (`INV-015`).
- `FMINE-REF-207` (exit 3): non-finite objective or Lagrangian dual evaluation, upper bound falling below selected value beyond numerical roundoff, invalid/non-monotone detection thinning (`d <= 0` or `d >= 1`), or degenerate `A4` Manski thinning interval.
- `FMINE-REF-301` (exit 7): attempting to export a `Full`-basis or `Full - Public` delta Fourmile valuation to a reader lacking the transfer-price MNPI wall (including `Public` and NGM-partner clearances).
- `FMINE-REF-302` (exit 7): attempting to read venture-scoped data across an unauthorized venture boundary.

## 6. Determinism class
- `src/lib.rs`, `src/portfolio.rs`, `src/fourmile.rs`, `src/pomdp_voi.rs`: `BitwisePortable` (pure arithmetic + `fmine_core::det::*` + `fmine_core::rand::PhiloxStream` + `BTreeMap`/`BTreeSet` canonical ordering, zero `HashMap`/`HashSet`, zero hardware FMA assumptions).

## 7. Evidence class of outputs
- Drill portfolio expected values and VOI splits are `ModelledUncalibrated` (`KnowledgeState::Estimated`, `EpistemicStatus::KnownUnknown(KuKind::Parametric)`) until out-of-sample drill outcomes are scored in the calibration ledger (`INV-006`). Fourmile intercept and timeline metadata anchor to `FACT` evidence rows `E656`–`E658`; illustrative drill-cost and shadow-value inputs are explicitly tagged as `DESIGN` fixture parameters.

## 8. Validity domain
- Static non-adaptive drill portfolio selection (`portfolio`) maximizing expected monotone submodular coverage $F(S)$ under a single budget $B \ge 0$ and two-level Pad → Parent → Wedge activation constraints.
- Adaptive sequential POMDP drill-target VOI (`pomdp_voi`) consuming Layer-`K1` [`fmine_explore::posterior_grid::SpatialIntensityGrid`] (`CoxLaplaceFit::to_posterior_grid`), enforcing `NS-09` dry-hole non-transfer in `CoxRegional` mode vs Koopman renormalization in `SingleTarget` mode, exact bounded-horizon (`1..=3`) Bellman lookahead over parent-to-wedge trees, lazy-CELF submodular optimization with Nemhauser–Wolsey `(1 − 1/e)` / Conforti–Cornuéjols curvature certificates, and `INV-015` UU flip margins (`FMINE-REF-204`).

## 9. Oracles
- Exact brute-force enumeration (`solve_exact_brute_force`) over synthetic pad/parent/wedge trees (`<= 20` holes) verifying `PO-LODE-15` upper bound validity and modular `(1 - 1/e)/2` knapsack ratio across randomized multi-pad, zero-setup, and matroid-capped instances.
- Fourmile surface directional fan vs. 2026 Bullion Hill decline vs. 2027 Goldrush MPD fixtures built from `E656` (`FM24-200D`, `FM24-209D`, `FM25-260DW1`), `E657`, and `E658`.
- Exact Gaussian-conjugate EVSI closed-form vs CRN Monte Carlo (`<= 1e-4`), `NS-09` dry-hole invariance, and exhaustive small-tree sequential Bellman DP (`solve_exact_sequential_voi_tree`, `<= 8` holes, depth `<= 4`) verifying `(1 − 1/e)` and adaptive POMDP optimality (`tests/pomdp_voi_e2e.rs`).

## 10. Known gaps
- Infinite-horizon continuous-assay POMDP value iteration beyond bounded rollout depth `3` and multi-stage stochastic price-deck trees remain future Phase C work.
- Corporate deal-card integration (`ProgramOption{deal}` in `fmine-capital`, §23) currently connects via `deal_net_share` per target realization.

## 11. Public API
- Crate root: `UsdM`, `UsdPerOz`, `Prob`
- `portfolio`: `MAX_BRUTE_FORCE_HOLES`, `PadKind`, `OreFeedClass`, `ProcessingShadowValues`, `WedgeHoleSpec`, `ParentHoleSpec`, `PadSpec`, `DepositScenarioTarget`, `PosteriorRealization`, `DrillPortfolioProblem`, `PortfolioOptimizerConfig`, `PortfolioStrategy`, `GuaranteedRatioRegime`, `ActivatedWedge`, `ActivatedParent`, `ActivatedPad`, `MarginalGainStep`, `PortfolioCertificate`, `ExactPortfolioOptimum`, `optimize_drill_portfolio`, `solve_exact_brute_force`
- `fourmile`: `FOURMILE_EVIDENCE_IDS`, `FourmileInterceptAnchor`, `EvaluationBasis`, `FourmileRefractorySplitReport`, `FourmileDualBasisProgram`, `fourmile_intercept_anchors`, `build_fourmile_problem`, `evaluate_fourmile_refractory_split`, `build_fourmile_dual_basis_program`
- `pomdp_voi`: `MAX_EXACT_TREE_CANDIDATES`, `MAX_EXACT_TREE_HORIZON`, `MAX_ROLLOUT_HORIZON`, `CurvatureUnit`, `ApproxRatioUnit`, `StdErrorUsdM`, `GaussianConjugateEvsiInput`, `GaussianConjugateEvsiResult`, `DryHoleBeliefUpdate`, `TargetEconomicSpec`, `SequentialHoleCandidate`, `SequentialMatroidConstraints`, `UnknownUnknownAllowance`, `SequentialVoiConfig`, `SequentialVoiProblem`, `SequentialStepRecord`, `SequentialVoiCertificate`, `ExactSequentialVoiOracle`, `evaluate_gaussian_conjugate_evsi`, `apply_dry_hole_update`, `optimize_sequential_voi_pomdp`, `solve_exact_sequential_voi_tree`

## 12. Proof obligations
- `BD-315` & `PO-LODE-15`: exhaustive brute-force verification across synthetic pad/parent/wedge trees (both fixed-charge and zero-setup modular regimes, with and without matroid caps) confirming `F(S_hat) <= OPT <= upper_bound_usd_m`, modular `(1 - 1/e)/2` knapsack ratio, exact Lagrangian dual optimality, submodularity spot-check (`PO-LODE-13`), bitwise determinism, Fourmile surface-fan vs. Bullion Hill decline vs. Goldrush MPD optimization, roaster-binding single- vs. double-refractory VOI flip (`E656`–`E657`), and NGM transfer-price wall refusal (`FMINE-REF-301`, `E658`).
- `NB-23.4` / `bd-s7mp.4`: closed-form Gaussian-conjugate EVSI vs CRN Philox MC (`<= 1e-4`), `NS-09` Cox dry-hole zero mass transfer vs `SingleTarget` Koopman renormalization, `A0..A4` absence thinning + Manski VOI interval, exhaustive small-tree verification of Nemhauser–Wolsey `(1 − 1/e)` + Conforti–Cornuéjols curvature + adaptive POMDP Bellman optimality (`adaptive_pomdp_voi_usd_m >= myopic`), `INV-015` missing-UU refusal (`FMINE-REF-204`), invalid thinning refusal (`FMINE-REF-207`), and `INV-002` all-false (`tests/pomdp_voi_e2e.rs`).
