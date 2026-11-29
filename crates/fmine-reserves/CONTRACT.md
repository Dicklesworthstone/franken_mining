# CONTRACT.md — `fmine-reserves`

## 1. Purpose
Hallmark resource and reserve register, signed human `CompetentPersonAct` authority records, and exact order-independent statement-to-statement roll-forward (`BD-222`, `PO-HALL-2`, plan §24). FrankenMining never classifies resources or reserves (`INV-002`, `G-HALL-1`): `reserve_disclosure_claim` is hard-wired `false`, every classification decision enters strictly through a human `CompetentPersonAct`, every `EstimateStatement` carries a `SnapshotTriple` and covering `CompetentPersonAct` references (`G-HALL-3`), public issuer assertions live in a distinct `IssuerReserveRow` type, and statement-to-statement roll-forwards reconcile exactly in reduced rational arithmetic with order-independent multi-factor Shapley attribution (`PO-HALL-2`).

- **Crate:** `fmine-reserves`
- **Layer:** K4
- **Subsystem:** Hallmark
- **LOC budget:** 20,000 planned / 23,000 ceiling
- **Allowed Module Families:** `["ledger", "register", "rollforward"]`

## 2. Inputs
- Human-authored [`register::CompetentPersonAct`] records (RPO membership, experience document reference, deposit scope, per-domain classification decisions with rationale, support-pack reference, non-zero signature digest, effective date).
- [`register::EstimateStatement`] records with [`register::SnapshotTriple`], [`register::StatementRow`]s (exact rational tonnages and metal quantities), `CompetentPersonAct` references, and [`fmine_claim::Confidentiality`] label.
- Public-lane imported issuer assertions ([`register::IssuerReserveRow`]), kept strictly distinct from `EstimateStatement`.
- Roll-forward drivers ([`rollforward::RollForwardDriver`]) or multi-factor lattice evaluations (`2^k` state values for `1 <= k <= 4` factors) for [`rollforward::shapley_decompose_factors`].
- Authority ledger cell (`fmine_ledger::l0::L0Ledger`) and `CellLease` for [`ledger::commit`].
- Dependencies: `fmine-claim`, `fmine-core`, `fmine-evidence`, `fmine-ledger` (`K4 -> S0`, `K4 -> S1`). Zero external crates, zero IO, zero clock access, zero bare `f64` public parameters (`L-6`).

## 3. Outputs
- Canonical `FMNE` v1 frames (`CPAC` for `CompetentPersonAct`, `ESTM` for `EstimateStatement`, `RSLG` for ledger versions, `RSRF` for roll-forward reconciliations) and BLAKE3 content digests.
- [`rollforward::StatementReconciliation`]: exact opening/closing metal totals, canonical sorted drivers, exact per-driver-kind subtotals (`BTreeMap<RollForwardDriverKind, ExactRatio>`), exact net change, and permutation-invariant BLAKE3 digest.
- Exact reserve replacement ratios ([`rollforward::compute_reserve_replacement`]) under named definitions (`NetAdditionsOverDepletion`, `GrossAdditionsOverDepletion`).
- Authority-ledger reads: [`ledger::current_statement`], [`ledger::current_cp_act`], and [`ledger::statement_history`].

## 4. Invariants
- **Never classifies (`INV-002`, `G-HALL-1`, `NONGOAL-003`):** `RESERVE_DISCLOSURE_CLAIM` is `false`; `EstimateStatement::reserve_disclosure_claim()` and `CompetentPersonAct::reserve_disclosure_claim()` are `const fn -> false` with no setter or override path.
- **Snapshot triple and CP act required (`G-HALL-3`):** every `EstimateStatement` has a non-zero `evidence_cut`, non-zero `spec_hash`, non-empty `projection_receipt_hashes`, and non-empty `cp_acts`; `verify_statement_cp_coverage` and `ledger::reserves_law` require every classified row's `(domain, class)` to be explicitly covered by a recorded/staged `CompetentPersonAct` for the same deposit.
- **Public issuer assertions stay separate (`G-HALL-3`, §24.3):** `IssuerReserveRow` is a separate type and cannot be written as an `EstimateStatement`.
- **Internal sensitivity blocked from public renderers (`G-HALL-5`):** `guard_public_render` refuses non-public `Confidentiality` labels or internal sensitivity blocks with `FMINE-REF-301` (exit 7).
- **Append-only authority (`INV-003`):** ledger records are written via `Put` and corrected via `Supersede` with a non-empty reason; `reserves_law` forbids changing `deposit_id` or `kind` on supersession and refuses dangling `supersedes` references.
- **Exact conservation & order-independence (`PO-HALL-2`, `INV-005`):** `reconcile_statements` sums drivers in reduced `ExactRatio` (`i128`) arithmetic and refuses any non-zero closure gap (`FMINE-REF-101`, never plugs). `shapley_decompose_factors` yields exact zero-residual attribution invariant under all `k!` factor permutations (`po_hall_2_rollforward::test_po_hall_2_shapley_and_reconciliation_exact_and_permutation_invariant`).

## 5. Refusals
- `ReservesError::Conservation` → `FMINE-REF-101` (statement-to-statement roll-forward fails to close exactly; non-zero closure gap).
- `ReservesError::BasisMismatch` → `FMINE-REF-105` (unit mismatch, deposit/kind mismatch between opening and closing statements, or duplicate/mismatched factor lattice keys).
- `ReservesError::Invalid` → `FMINE-REF-109` (invalid calendar date, malformed identifier, zero/negative tonnage or denominator, empty rows/snapshot, `tonnes == None` on non-`ProcessInventory` row, `ProcessInventory` row when excluded, class/kind mismatch, non-positive depletion in reserve replacement, or `k` outside `1..=4` in Shapley decomposition).
- `ReservesError::ClassifierForbidden` → `FMINE-REF-109` (`G-HALL-1`: software classification attempt refused).
- `ReservesError::MnpiWall` → `FMINE-REF-301` (`G-HALL-5`: non-public statement or internal sensitivity block offered to a public renderer).
- `ReservesError::MissingCompetentPersonAct` → `FMINE-REF-304` (`G-HALL-3`: statement lacks a covering `CompetentPersonAct` for one or more rows or cites an unrecorded CP act).
- `ReservesError::Corrupt` → `FMINE-REF-505` (non-canonical or corrupted `FMNE` frame bytes).
- `ReservesError::Ledger` keeps `fmine-ledger` codes (`KeyAlreadyExists` → `FMINE-REF-502`, `KeyNotFound` → `FMINE-REF-201`, `ConservationViolation` → `FMINE-REF-101`).

## 6. Determinism class
`BitwisePortable` (plan §29.2): exact reduced `i128` rational arithmetic (`ExactRatio`), integer calendar dates, `BTreeMap`/`BTreeSet` ordered collections, canonical `FMNE` framing, and BLAKE3 digests. Zero floating-point operations.

## 7. Evidence class of outputs
Authoritative register records (`CompetentPersonAct`, `EstimateStatement`) carry human-attested classification provenance without upgrading underlying geological evidence (`INV-006`). Roll-forward reconciliations are deterministic exact arithmetic derivations over cited opening/closing statements and driver evidence digests; `reserve_disclosure_claim` is unconditionally `false`.

## 8. Validity domain
- Exact rational arithmetic uses `i128` numerators and positive `i128` denominators; arithmetic overflow refuses with `FMINE-REF-109` rather than wrapping or truncating.
- Multi-factor Shapley decomposition supports `1 <= k <= 4` orthogonal factors (`2^k` lattice points, `k! <= 24`).
- `StatementRow` in this first slice carries single-metal exact quantities and scalar attributable ownership `(0, 1]`; multi-metal per-row attributes, two-significant-digit disclosure renderers (`BD-293`), classification support packs (`BD-223`), and full bitemporal `OwnershipRef` / `Tenure` `G-HALL-6` (`BD-294`) build directly on top of this register.

## 9. Oracles
- Exact algebraic identities for `PO-HALL-2`: `opening + Σ(drivers) == closing` and `Σ_i φ_i == v(all_new) - v(all_old)` across all `24` (`4!`) factor permutations and `200` seeded random `PhiloxStream` roll-forward reconciliations.
- Hand-worked multi-factor Shapley decomposition (exact rational synergy splitting `1/2`, `1/3`, `1/6` weights) and hand-worked reserve replacement ratios (`190% = 19/10`, `100% = 1/1`).
- Negative controls: non-zero closure gap (`FMINE-REF-101`), unit mismatch (`FMINE-REF-105`), missing/uncovered `CompetentPersonAct` (`FMINE-REF-304`), non-public render (`FMINE-REF-301`), tampered canonical frame (`FMINE-REF-505`), and `reserves_law` commit refusals.

## 10. Known gaps
- Classification support pack assembly without class labels (`BD-223`) is not yet implemented.
- Code-specific disclosure renderers (`JORC 2012`, `JORC 2026 draft`, `NI 43-101`, `S-K 1300`, `CRIRSCO`) and two-significant-digit Pueblo Viejo table rendering (`BD-293`, `PO-HALL-1`) are downstream beads.
- Bitemporal `OwnershipRef` (funded vs free-carried, control vs economic interest) and `Tenure` permit-expiry `G-HALL-6` flags (`BD-294`) are downstream beads.
- Public-lane Barrick 2019–2025 reserve roll-forward fixture verification (`GATE-HALL-01`) belongs to `BD-224` / `BD-293`.

## 11. Public API
- `RESERVE_DISCLOSURE_CLAIM`, `ReservesError`
- `register::{ExactRatio, MetalUnit, ExactQuantity, DryTonnes, DateYmd, SnapshotTriple, StatementKind, ResourceClass, ReserveClass, ClassificationLabel, SourceKind, ProcessRoute, PointOfReference, MetalStage, ProcessInventoryInclusion, ResourceInclusion, QpRelationship, Item22Treatment, StatementRow, ClassificationDecision, CompetentPersonAct, EstimateStatement, IssuerReserveRow, verify_statement_cp_coverage, guard_public_render, guard_no_software_classification}`
- `ledger::{KEY_PREFIX, ReservesRecordKind, ReservesRecord, ReservesVersion, ReservesChange, record_key, parse_key, encode_version, decode_version, delta_ops, batch_for, reserves_law, commit, current_statement, current_cp_act, statement_history}`
- `rollforward::{RollForwardDriverKind, RollForwardDriver, ReserveReplacementDef, FactorSpec, StatementReconciliation, reconcile_statements, compute_reserve_replacement, shapley_decompose_factors}`

## 12. Proof obligations
- `PO-HALL-2` (`BD-222`): `po_hall_2_rollforward::test_po_hall_2_shapley_and_reconciliation_exact_and_permutation_invariant`, `po_hall_2_rollforward::test_po_hall_2_seeded_property_200_reconciliations_exact_and_order_independent`, `po_hall_2_rollforward::test_po_hall_2_refuses_closure_gap_unit_mismatch_and_zero_depletion`, `po_hall_2_rollforward::test_g_hall_3_cp_act_ledger_law_inv_002_and_g_hall_5_guards`.
