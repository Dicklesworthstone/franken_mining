# CONTRACT.md — `fmine-explore`

## 1. Purpose
Lodestar K1 exploration data model, effort accounting, five-class absence taxonomy, and cover-aware detection-thinning kernel (`BD-231`, plan §11.3–§11.4):
- `model`: CRS-bound `GeoCoord`, `DepositRecord` (with Good–Turing `k*` novel-type simplex `DepositTypeProbs`, censored `MarkRecord`, optional `DiscoveryEvent`, aggregation rule id, and `SourceAnchor` provenance), `EffortRecord` (method, geometry, valid interval, `MethodSpec` with line spacing / depth of investigation / detection limits, and `CoverageConfidence`), IDEA-protocol `ElicitationRecord` (`n90 <= n50 <= n10`), and versioned `TractMap`;
- `absence`: all five §11.3 absence classes (`A0NotLooked`, `A1LookedInsensitive`, `A2LookedSensitiveNothing`, `A3FoundSubEconomic`, `A4EffortSuspectedUnrecorded`), their exact `fmine_evidence::KnowledgeState` mapping, and cover-vs-DOI detection-thinning classification ensuring transported cover enters detection `q_j` and never existence `λ`;
- `intercept`: exact interval remainder-grade arithmetic and disclosure-flag auditing (`BD-350.S2`, `bd-gqu3.1`) over public drill-release intercepts, with exact `ft -> m` (`3048/10000`) and `oz/st -> g/t` (`240/7`) conversions, bottom-up nested inclusion evaluation, overlap and non-positive-remainder refusals, and canonical `DRI1` SHA-256 audit digests.

- **Crate:** `fmine-explore`
- **Layer:** K1
- **Subsystem:** Lodestar
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["model", "absence", "three_part", "intercept", "posterior_grid"]`

## 2. Inputs
- Exploration deposit records, historical effort records, tract definitions, and elicitation records expressed strictly in `fmine_crs::CrsId`, `fmine_units::ExactQty`, and `fmine_core::{ObjectId, SourceAnchor}` (zero bare `f64` parameters in public K-layer signatures; L-6).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-crs`, `fmine-evidence`, `fmine-claim` (`K1 → S0`, zero external crates, zero I/O/clocks/threads; L-3).

## 3. Outputs
- Validated `DepositRecord`, `EffortRecord`, `ElicitationRecord`, `TractMap`, canonical SHA-256 digests, and typed `AbsenceAssessment` carrying `AbsenceClass`, exact `KnowledgeState`, exact thinning hazard `H` or Manski bound `[0, π_era_max]`, and CRS-checked diagnostics.
- Structured `ExploreError` mapped to registered `FMINE-REF-*` refusal codes.

## 4. Invariants
- **CRS discipline (`G-CRS-1`, `BD-033`):** comparing or intersecting coordinates with differing `fmine_crs::CrsId` refuses with `FMINE-REF-106` (`CrsUnregisteredOrIncompatible106`).
- **Good–Turing novel-type slot (`§11.4`, `GB-09`):** `DepositTypeProbs` requires non-negative named-type probabilities plus an explicit `k_star_novel` slot summing exactly to `1`.
- **Absence of evidence is never zero (`§11.3`, `BD-231`):**
  - `A0NotLooked` → `KnowledgeState::NotObservable` (zero likelihood penalty);
  - `A1LookedInsensitive` (e.g. soil geochem over deep transported cover where `q_j <= q_min`) → `KnowledgeState::NotObservable` (cover attenuates detection `q_j`, never existence `λ`);
  - `A2LookedSensitiveNothing` (effective hazard `H > 0`) → `KnowledgeState::Estimated`;
  - `A3FoundSubEconomic` (occurrence with censored mark) → `KnowledgeState::Known`;
  - `A4EffortSuspectedUnrecorded` (`CoverageConfidence::Low | Unknown`) → `KnowledgeState::Unknown`. When
    only historical effort is present the bounds are `[0, π_era_max]`. With recorded surveys the lower bound
    retains supported sensitive hazard and the upper bound also admits the historical contribution.
- DESIGN. `assess_site` returns the matching uncensored catalogue IDs as positive observations. The absence-only
  interface refuses those locations with `FMINE-REF-203`. A3 reports the nearest censored record, breaking ties
  by ID. Its detection bounds describe the supplied surveys. Conflicting records for one ID refuse.
- **IDEA elicitation monotonicity (`§11.3`):** `ElicitationRecord` enforces `n90 <= n50 <= n10` and `PrefixKind::Calibration` on `seeds_scored`.
- DESIGN (BD-350.S2). A strictly negative upper remainder-grade bound is an
  `inconsistent_metal_balance` review flag under the length-weighted model. Audit output keeps the
  exact bounds. A rounding interval containing zero is compatible with a nonnegative remainder.

## 5. Refusals
- DESIGN. A repeated effort ID with identical fields contributes once to intersecting effort and cumulative
  detection hazard. Different records under one ID refuse with `FMINE-REF-507`. Separately identified surveys
  still accumulate. Detecting one campaign filed under different IDs requires additional source lineage.
- `ExploreError::CrsMismatch` → `FMINE-REF-106` (exit 3): attempting to combine or intersect points across incompatible `CrsId`s (`G-CRS-1`).
- `ExploreError::InvalidSimplex` / `ExploreError::InvalidRecord` / `ExploreError::Overflow` → `FMINE-REF-109` (exit 3): probabilities not summing to `1`, negative physical depths/grades/tonnages, non-monotone elicitation quantiles, or arithmetic overflow.
- `ExploreError::MissingProvenance` → `FMINE-REF-107` (exit 3): empty source locator or missing aggregation rule.

## 6. Determinism class
All files (`lib.rs`, `model.rs`, `absence.rs`, `three_part.rs`, `intercept.rs`, `posterior_grid.rs`) declare `//! Determinism: BitwisePortable`. Coordinate, depth, detection, and simplex arithmetic uses exact `i128` rationals (`ExactQty`) over `BTreeMap` collections; `posterior_grid` uses `fmine_core::det` transcendentals and canonical `SPGR` v1 BLAKE3 digests.

## 7. Evidence class of outputs
Data model and absence-class classifier preserve input provenance without upgrading evidence classes; `AbsenceClass` projects strictly to its §11.3 `KnowledgeState`.

## 8. Validity domain
- Exact rational exploration coordinates, cover depths, DOI thresholds, and simplex weights within `i128` `ExactQty` bounds.
- Planar distance comparisons and site queries require a local metric grid or a valid UTM zone (1–60).
  Geographic degree coordinates refuse with `FMINE-REF-106`. Project them using `fmine-crs` upstream.

## 9. Oracles
- Data model construction, Good–Turing simplex closure, CRS mismatch refusal, IDEA elicitation checks, and all five §11.3 absence-class scenarios (`A0..A4`, including 60 m cover masking soil geochemistry and unrecorded 1987 RAB drilling producing Manski bounds) in `model::tests::test_explore_data_model_simplex_crs_and_elicitation` and `absence::tests::test_all_five_absence_classes_and_cover_thinning_law`.

## 10. Known gaps
- Thinned marked Cox process SPDE/GMRF inference (`BD-233`), USGS three-part MapMark4 parity (`BD-235`), and adaptive sequential POMDP drill-target VOI (`NB-23.4` / `bd-s7mp.4`) build on top of this crate's `K1` data model and `posterior_grid` exchange contract in `fmine-infer` and `fmine-prospect` with zero `E -> E` coupling (`L-1`).

## 11. Public API
- `ExploreError`
- `model::{ExploreMethod, Ingredient, CoverageConfidence, GeoCoord, DepositTypeProbs, MarkRecord, DiscoveryEvent, DepositRecord, MethodSpec, EffortRecord, ElicitationRecord, Tract, TractMap}` (`BD-231`)
- `absence::{AbsenceClass, AbsenceAssessment, SiteAssessment, assess_site, effective_detection_q, classify_site_absence}` (`BD-231`, plan §11.3)
- `posterior_grid::{GridProbability, GridExpectedCount, GridLogVariance, GridCovariance, GridArea, GridLogIntensity, SearchMode, AbsenceCode, TargetPosteriorCell, CovarianceEntry, SpatialIntensityGrid, TargetPosteriorGrid}` (`NB-23.4` / `bd-s7mp.4`, `K1` typed spatial posterior exchange contract decoupling `fmine-infer` and `fmine-prospect`)
- `three_part::{MAPMARK4_DEGENERATE_FALLBACK_ID, UndiscoveredCountPmf, GradeTonnageDeposit, ThreePartEndowmentSummary, ThreePartClaimLineage, simulate_three_part_endowment, ks_two_sample_exact, compose_three_part_endowment_claim}` (`BD-235`, `BD-042`, N0 MapMark4-degenerate three-part endowment simulator and `Claim`/`ClaimDag` provenance composition, `PO-LODE-5`)

## 12. Proof obligations
- `BD-231` (deposits, effort, elicitation, tract map, CRS enforcement): `model::tests::test_explore_data_model_simplex_crs_and_elicitation`.
- `BD-231` / §11.3 (all five absence classes `A0..A4` and cover-vs-DOI detection thinning): `absence::tests::test_all_five_absence_classes_and_cover_thinning_law`.
- `BD-235` / `PO-LODE-5` (N0 three-part endowment Wald mean & exact two-sample KS < 0.02): `three_part::tests::test_three_part_n0_endowment_wald_mean_and_ks_stability`.
- `BD-042` / `NL-1..NL-8` (production K1 `compose_binary`/`ClaimDag`/MapMark4 fallback wiring): `three_part::tests::test_three_part_claim_composition_dag_and_mapmark_fallback`.
- `NB-23.4` / `bd-s7mp.4` (`K1` `SpatialIntensityGrid` validation, CRS/simplex/Cauchy–Schwarz refusals, `SPGR` v1 digest determinism): `posterior_grid::tests::spatial_intensity_grid_validates_and_digests_deterministically` and `posterior_grid::tests::spatial_intensity_grid_refuses_crs_simplex_and_cauchy_schwarz_violations`.
