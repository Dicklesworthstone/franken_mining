# CONTRACT.md — `fmine-estimate`

## 1. Purpose
Strata Layer-E estimation orchestration and certification crate (`fmine-estimate`, plan §13.8–§13.12; `BD-268`, `BD-269`). Orchestrates `fmine-belief` specs, `as_of_decision` cuts, physical regularization, and ensemble `TonnageGradeCertificate`s from an immutable `SnapshotTriple { data_cut_digest_hex, code_rev, seed_root }` (`runner`), enforces the `GATE-STRATA-G3` synthetic-truth calibration gate over `>= 50` panels with honest fallback to `DeclaredOk`-only uncalibrated mode (`calibration`), and emits self-verifying `EstimationCertificate`s with independent QP replay verification (`certificate`, `GATE-STRATA-G5` = `GATE-HALL-02`).

- **Crate:** `fmine-estimate`
- **Layer:** E
- **Subsystem:** Strata
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["calibration", "certificate", "runner", "scheduler"]`

## 2. Inputs
- `scheduler::incremental::BrickSnapshotInput` supplies one domain's fixed regeneration recipe,
  explicit support/CRS/code revision, immutable data-vintage digest, complete before/after observation
  inventories with stable sample IDs and logical source-page IDs, active brick coordinates, transform
  training values/tails, summary metadata, and generation quotas. The owning adapter must admit the
  observations at the declared availability and custody cut before calling this pure engine.
- `SnapshotTriple` (`data_cut_digest_hex`, `code_rev`, `seed_root`), `BeliefSpecInput`, candidate `AssayCutCandidate`s (`INV-016`), `TonnageGradeInput`, and optional `ClassificationSupportInput`.
- Panel-level synthetic-truth vs nominal 80% `[p10, p90]` metal intervals (`>= 50` panels), injected vs recovered F2 bias, and post-12-period residual resource bias (`GateStrataG3Input`).
- Original and independently replayed `EstimationCertificate`s (`ReplayVerificationInput`).
- Dependencies: `fmine-core`, `fmine-units`, `fmine-time`, `fmine-evidence`, `fmine-claim`, `fmine-numerics`, `fmine-calib`, `fmine-geostat`, `fmine-belief` (downward-only `E -> K3/K2/K0/S0`, zero I/O, zero bare `f64` parameters in `pub fn` per `L-6`).

## 3. Outputs
- The incremental scheduler returns an immutable `BrickSnapshot` and, on update, the retained previous
  anchor/vintage, new vintage, rebuilt/reused/removed bricks, canonical invalidation causes, dependent
  sample/page IDs, and the complete final physical summaries and realization roots. Page IDs are logical
  source dependencies, not measured I/O. Physical summaries and exact cutoff contributions are sealed with
  the realization and dependency digests; changing only the vintage changes the snapshot anchor.
- `EstimationRunReport`, `GateStrataG3Report` (with `GateStrataG3Verdict::{Passed, FallbackUncalibratedDeclaredOkOnly}`), `EstimationCertificate` (carrying canonical `FMNE`+`ECER` BLAKE3 digest), and `QpReplayVerificationReport`.
- All outputs permanently carry `reserve_disclosure_claim = false`, `execution_authorized = false`, and `regulatory_compliance_claim = false` (`INV-002`).

## 4. Invariants
- DESIGN (bd-o7rb, §13.7). `DomainSnapshot` takes one domain's complete as-of sample set in
  original units, the grid's CRS, a pinned data vintage and a fixed brick-to-page layout.
  `refresh` checks the adapter's observed folded digests against the immutable prior set
  before comparing ordered kriging neighbours and physical nearest distances at every node.
  Changed contributions and retained ones enter the same canonical reduction. Uncertain
  dependencies, soft contacts and global parameter changes rebuild the domain. The adapter
  supplies the authorized cut, reads the pages and publishes only the completed result.
- DESIGN (`bd-o7rb`, PO-STRATA-7): compare complete old/new inventories through the existing anisotropic
  index with the exact regeneration tie order. New, removed, moved, corrected and domain-transferred samples
  invalidate every affected brick. Nearest-data metadata also depends on observations outside the kriging
  radius. Global recipe changes and uncertain dependencies force full regeneration. Reused summaries are
  checked against their original immutable anchor; partial updates never mutate the old snapshot.
- **INV-016 (`FMINE-REF-108`):** Any estimation run containing an assay with `availability_time > EvidenceCut.availability_cutoff_ns` is refused prior to projection.
- **INV-012:** Estimation also requires each candidate's commit to be visible under its own cell's anchor and its physical support to overlap the cut. Tests `estimation_refuses_assays_committed_after_its_evidence_cut`, `estimation_refuses_assays_outside_its_physical_cut`, and `estimation_checks_each_cells_anchor_and_inclusive_availability_boundary` exercise the production runner. `estimation_certificate_binds_canonical_per_cell_anchor` covers the specification and certificate identities.
- **GATE-STRATA-G3 (`PO-STRATA-6`, `BD-268`):** Requires `>= 50` panels, 80%-interval coverage in `[0.72, 0.88]`, F2 bias recovery error `<= 0.02`, and post-12-period resource bias `< 0.02`; failure explicitly downgrades `EvidenceClass` to `ModelledUncalibrated` and disables probabilistic management claims (`INV-006`).
- **GATE-STRATA-G5 (`PO-HALL-3`, `BD-269`):** Independent replay from the same `SnapshotTriple` and inputs must yield a bit-identical certificate digest; mismatch refuses with `FMINE-REF-502`.

## 5. Refusals
- `FMINE-REF-505` on a changed or missing prior brick. `FMINE-REF-502` on an absent
  vintage or changed samples under an unchanged vintage.
- `FMINE-REF-102` (`SupportMismatch102`): assay physical support outside the requested evidence cut.
- `FMINE-REF-108` (`AssayLookahead108`): lookahead assay entering an estimation run (`INV-016`).
- `FMINE-REF-109` (`OutsidePhysicalDomain109`): empty snapshot triple, `< 50` panels in `GATE-STRATA-G3`, inverted interval `p10 > p90`, or non-finite inputs.
- `FMINE-REF-202` (`NotObservable202`): assay authority cell absent from the evidence-cut anchor.
- `FMINE-REF-502` (`StaleAnchor502`): assay commit beyond its cell's evidence-cut anchor, `GATE-STRATA-G5` replay digest mismatch, or stale belief cut.
- `FMINE-REF-505` (`DigestMismatch505`): incremental cached summaries, contributions, realization digests, or dependencies fail their seal or retained snapshot anchor.

## 6. Determinism class
`BitwisePortable` (plan §29.2): canonical `Encoder` + BLAKE3 framing over bit-exact upstream `fmine-belief` projections.

## 7. Evidence class of outputs
`ModelledCalibrated` ONLY when backed by a passing `GateStrataG3Report`; otherwise `ModelledUncalibrated` (`INV-006`).

## 8. Validity domain
- Deterministic estimation runs over validated `fmine-belief` realization ensembles and synthetic-truth panel calibration benches (`>= 50` panels).

## 9. Oracles
- FACT. `tests/tiled_brick_scheduler.rs` compares incremental and full synthetic schedules,
  including additions, removals, a corrected value, distance-only changes and interruption.
  The index visits the domain to select work. No 100-million-block performance claim follows.
- Known-answer `GATE-STRATA-G3` pass (`40/50 = 0.80` coverage in `[0.72, 0.88]`, bias errors within `±2%`) vs fail (`25/50 = 0.50` coverage -> `FallbackUncalibratedDeclaredOkOnly`).
- Exact `GATE-STRATA-G5` snapshot-triple replay digest identity and tamper refusal (`FMINE-REF-502`).

## 10. Known gaps
- The incremental scheduler retains compact summaries in memory and rebuilds dependency queries over
  supplied inventories. It does not provide a persisted cache format, out-of-core page ownership, a
  100-million-block scale result, a 5% dirty-brick guarantee, or field calibration. The new schedule digest
  binds physical summaries and exact contributions as well as realization hashes; it is distinct from the
  existing tiled scheduler's `STSC` digest. Both paths must yield the same physical totals and roots.
- Deterministic single-node memory-bounded out-of-core brick tiling (`scheduler::execute_tiled_brick_schedule`, `NB-21.1`) with `SparseBrickSummaryGrid` (`<= 64 B/block`) and §26.7 `Budget` metering (`OnExhaust::Cancel`) is implemented and tile-partition-invariant; end-to-end Strata verification across anisotropic ball-tree parity, Vecchia `N = 1,024` dense Cholesky audit, Hermite DGM/UC/LUC + E029, ILR/MAF/PPMT + `G-STRATA-11`, and live `fmine strata` CLI envelopes is covered by `NB-21.3` (`fmine-geostat::tests::strata_scalability_and_vecchia`, `fmine-verify::tests::strata_advanced_e2e`); distributed multi-node 64-core wall-clock benchmarking (`GATE-STRATA-G2`) belongs to target-hardware verification.

## 11. Public API
- `scheduler::{execute_tiled_brick_schedule, DomainCut, DomainSnapshot, RebuildCause}`.
  `affected()` and `touched_pages()` name regenerated bricks and their logical pages.
  The report covers the whole domain. Resident voxels and metered regeneration costs cover
  the work performed in this call.
- `scheduler::incremental::{BrickConditioningRecord, BrickSnapshotInput, BrickSnapshotReport,
  BrickSnapshot, BrickInvalidation, BrickUpdateReport, build_brick_snapshot, update_brick_snapshot}`
- `calibration::{PanelIntervalCheck, GateStrataG3Input, GateStrataG3Verdict, GateStrataG3Report, evaluate_gate_strata_g3}`
- `certificate::{SnapshotTriple, EstimationCertificate, ReplayVerificationInput, QpReplayVerificationReport, verify_qp_replay}`
- `runner::{EstimationRunInput, EstimationRunReport, execute_estimation_run}`

## 12. Proof obligations
- `BD-268` (`GATE-STRATA-G3` 50-panel 80%-interval coverage pass & fallback downgrade to `ModelledUncalibrated`), `BD-269` (`GATE-STRATA-G5` snapshot-triple replay digest identity & tamper refusal), and `INV-016` lookahead refusal in orchestrated `execute_estimation_run`: `tests/strata_estimate.rs`.
