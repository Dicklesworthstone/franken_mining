# CONTRACT.md — `fmine-belief`

## 1. Purpose
Strata subsurface belief ledger kernel (`fmine-belief`, Layer K3, plan §13.3–§13.11) implementing `BeliefSpec`, `EvidenceCut` (`as_of_decision` `INV-016`), and `G-STRATA-1..11` epistemic guards (`spec`), local polyharmonic-cubic RBF implicit geological contact fields and CSG design envelopes (`implicit`), density-weighted physical-space sub-cell regularization with `ConservationWitness` and `RegenerationWitness` (`realization`), and ensemble `TonnageGradeCertificate` & `ClassificationSupportPack` block-model projections (`projection`).

- **Crate:** `fmine-belief`
- **Layer:** K3
- **Subsystem:** Strata
- **LOC budget:** 25,000 planned / 29,000 ceiling
- **Allowed Module Families:** `["implicit", "projection", "realization", "spec"]`

## 2. Inputs
- `EvidenceCut` with a per-cell `Anchor`, physical validity interval, `availability_cutoff_ns`, and assay `QuadTemporalStamp`s (`INV-012`, `INV-016`), `AttributeSpec` additivity declarations (`G-STRATA-1`), importance-sampling particle weights (`G-STRATA-8`), geological intercept contradictions (`G-STRATA-9`), and below-detection handling modes (`G-STRATA-10`).
- Signed-distance control points `(x, y, z, d)` for local polyharmonic-cubic RBF implicit surface fitting (`implicit`) and soft-contact blending bandwidths.
- Fine-support sub-cell volumes, dry densities, and grades (`realization`) plus brick regeneration digest receipts (`G-STRATA-5`) and transform-space declarations (`G-STRATA-11`).
- Multi-realization SMU/panel mass & metal ensembles, declared cut-off grades, support & grid-frame descriptors (`G-STRATA-2`, `G-STRATA-3`), staleness state (`G-STRATA-6`), and extrapolation distance/range inputs (`G-STRATA-7`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib`, `fmine-geostat` (downward-only `K3 -> K2/K0/S0`, zero I/O, zero bare `f64` parameters in `pub fn` per `L-6`).

## 3. Outputs
- `BeliefSpecDigest`, `ParticleEssReport`, `InterceptConflictReport`, `ImplicitRbfModel` + `ImplicitEvalReport`, `RegularizedBlockReport` (carrying `ConservationWitness`), `RegenerationAuditReport`, `TonnageGradeCertificate`, and `ClassificationSupportPack`.
- All outputs permanently carry `reserve_disclosure_claim = false`, `execution_authorized = false`, and `regulatory_compliance_claim = false` (`INV-002`; never classifies a resource or reserve).

## 4. Invariants
- **INV-016 (`FMINE-REF-108`):** `as_of_decision` refuses any assay whose `availability_time > availability_cutoff_ns`.
- **INV-012:** Every candidate assay must be committed under its own authority cell's high-water mark and overlap the half-open physical cut. The complete candidate batch passes before estimation. `SpecHash` uses `BSFC` version 2, binding cell names and sequences in canonical order. Callers of the earlier scalar-cut API supply an explicit per-cell anchor when rebuilding a specification.
- Specification identity also binds each attribute's additivity, optional blend rule, and censoring treatment. `belief_spec_identity_binds_attribute_aggregation_and_censoring_rules` covers semantic mutations.
- **G-STRATA-1 / G-STRATA-11 (`FMINE-REF-103`):** Refuses aggregating `NonAdditive`/`Ordinal`/`Categorical` attributes without a blend rule and refuses averaging transformed (`NormalScore`, `Ilr`, `Maf`, `Ppmt`) values across supports prior to back-transformation.
- **G-STRATA-2 / G-STRATA-3 (`FMINE-REF-102`, `FMINE-REF-106`):** Refuses mixing supports without an explicit operator or mixing grid frames.
- **G-STRATA-4 (`PO-STRATA-3`, `INV-005`):** Density-weighted regularization conserves total dry mass and metal to `<= 1e-9` relative residual.
- **G-STRATA-5 (`PO-STRATA-1`):** Regenerated brick BLAKE3 digest mismatch marks the brick `Corrupt` and refuses publication.
- **G-STRATA-7 / G-STRATA-8:** Blocks beyond `k * range` are tagged `Extrapolated` and excluded from `ClassificationSupportPack`; particle `ESS < 0.3 * N` flags `HyperDegenerate`.
- **INV-014:** Ensemble tonnage-grade certificates derive grade strictly as `metal / tonnes`, never averaging grades directly.

## 5. Refusals
- `FMINE-REF-101` (`Conservation101`): physical sub-cell regularization mass/metal conservation failure (`G-STRATA-4`, `INV-005`).
- `FMINE-REF-102` (`SupportMismatch102`): mixing incompatible supports (`G-STRATA-2`) or an assay outside its evidence cut's physical period.
- `FMINE-REF-103` (`NonAdditiveAverage103`): unblended non-additive aggregation (`G-STRATA-1`) or transform-space averaging (`G-STRATA-11`).
- `FMINE-REF-106` (`CrsUnregisteredOrIncompatible106`): incompatible grid frames (`G-STRATA-3`).
- `FMINE-REF-108` (`AssayLookahead108`): assay `availability_time` after `EvidenceCut` cutoff (`INV-016`).
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): singular RBF geometry, negative volumes/densities/weights, or non-finite parameters.
- `FMINE-REF-202` (`NotObservable202`): an assay's authority cell is missing from the cut anchor, or below-detection values substituted by arbitrary constants (`G-STRATA-10`).
- `FMINE-REF-502` (`StaleAnchor502`): assay commit beyond its cell's high-water mark, `G-STRATA-5` brick digest corruption, or `G-STRATA-6` stale belief cut blocked from disclosure packs.

## 6. Determinism class
`BitwisePortable` (plan §29.2): uses exclusively `fmine_core::det::{exp, ln, sqrt}`, deterministic pivoting in RBF linear solves, and canonical BLAKE3 framing.

## 7. Evidence class of outputs
Modelled uncalibrated (`EvidenceClass::ModelledUncalibrated`) until calibrated through `fmine-estimate` (`GATE-STRATA-G3`, `INV-006`).

## 8. Validity domain
- Local polyharmonic-cubic RBF interpolation with linear polynomial drift for non-coplanar control sets (`>= 5` points), exact finite sub-cell physical regularization, and finite realization ensembles.

## 9. Oracles
- Exact RBF reproduction (`|f(x_i) - d_i| < 1e-9`) on analytic planar and spherical geological contacts.
- Exact density-weighted mass & metal conservation (`residual < 1e-12`) vs biased unweighted grade average on heterogeneous-density sulphide/oxide sub-cells (`G-STRATA-11`).
- Exact particle ESS identity (`ESS = N` for uniform weights, `ESS = 1` for single dominant particle -> `HyperDegenerate`).

## 10. Known gaps
- Large-scale `10^6`-point partition-of-unity FMM RBF acceleration and out-of-core `10^8`-block brick paging (`GATE-STRATA-G4`) follow in later Strata slices.

## 11. Public API
- `spec::{SpecHash, BeliefAdditivity, CensoredHandling, EvidenceCut, AssayCutCandidate, AttributeSpec, BeliefSpecInput, BeliefSpecDigest, ParticleEssInput, ParticleEssReport, InterceptConflictInput, InterceptConflictReport, hash_belief_spec, check_as_of_decision_assays, check_additivity_aggregation, check_censored_handling, evaluate_particle_ess, evaluate_intercept_conflict}`
- `implicit::{RbfControlPoint, ImplicitRbfInput, ImplicitRbfModel, ImplicitQueryPoint, ImplicitEvalReport, CsgOp, CsgEnvelopeInput, CsgEnvelopeReport, fit_implicit_rbf, evaluate_implicit_rbf, evaluate_csg_envelope}`
- `realization::{TransformSpace, SubCellSample, RegularizeBlockInput, ConservationWitness, RegularizedBlockReport, BrickRegenCheckInput, BrickIntegrityState, RegenerationAuditReport, regularize_physical_block, audit_brick_regeneration}`
- `projection::{BeliefStaleness, GridFrameId, RealizationBlockSample, TonnageGradeInput, CutoffDistributionRow, TonnageGradeCertificate, ClassificationBlockMetric, ClassificationSupportInput, ClassificationSupportPack, build_tonnage_grade_certificate, build_classification_support_pack}`

## 12. Proof obligations
- `G-STRATA-1..11`, `INV-016` lookahead refusal, local cubic-RBF exact interpolation on planar & spherical contacts, density-weighted physical regularization conservation vs unweighted trap, `G-STRATA-5` brick tamper detection, and `TonnageGradeCertificate` + `ClassificationSupportPack` extrapolation exclusion: `tests/strata_belief.rs`.
