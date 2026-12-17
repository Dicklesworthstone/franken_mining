# CONTRACT.md — `fmine-reserves`

## 1. Purpose
Hallmark resource and reserve register, signed human `CompetentPersonAct` authority records, and exact order-independent statement-to-statement roll-forward (`BD-222`, `PO-HALL-2`, plan §24). FrankenMining never classifies resources or reserves (`INV-002`, `G-HALL-1`): `reserve_disclosure_claim` is hard-wired `false`, every classification decision enters strictly through a human `CompetentPersonAct`, every `EstimateStatement` carries a `SnapshotTriple` and covering `CompetentPersonAct` references (`G-HALL-3`), public issuer assertions live in a distinct `IssuerReserveRow` type, and statement-to-statement roll-forwards reconcile exactly in reduced rational arithmetic with order-independent multi-factor Shapley attribution (`PO-HALL-2`).

- **Crate:** `fmine-reserves`
- **Layer:** K4
- **Subsystem:** Hallmark
- **LOC budget:** 20,000 planned / 23,000 ceiling
- **Allowed Module Families:** `["ledger", "ownership", "register", "render", "replay", "rollforward", "support_pack"]`

## 2. Inputs
- Human-authored [`register::CompetentPersonAct`] records (RPO membership, experience document reference, deposit scope, per-domain classification decisions with rationale, support-pack reference, non-zero signature digest, effective date).
- [`register::EstimateStatement`] records with [`register::SnapshotTriple`], [`register::StatementRow`]s (exact rational tonnages and metal quantities), `CompetentPersonAct` references, and [`fmine_claim::Confidentiality`] label.
- Public-lane imported issuer assertions ([`register::IssuerReserveRow`]), kept strictly distinct from `EstimateStatement`.
- Roll-forward drivers ([`rollforward::RollForwardDriver`]) or multi-factor lattice evaluations (`2^k` state values for `1 <= k <= 4` factors) for [`rollforward::shapley_decompose_factors`].
- Authority ledger cell (`fmine_ledger::l0::L0Ledger`) and `CellLease` for [`ledger::commit`].
- Dependencies include `fmine-econ` (K1) for typed price decks, `fmine-units` for Money, `fmine-claim`, `fmine-core`, `fmine-evidence`, `fmine-ledger` and `fmine-registry`. Zero external crates, zero IO, zero clock access, zero bare `f64` public parameters (`L-6`).
- DESIGN (bd-m23m). In a roll-forward, `ownership_basis` names the basis of **all** quantities and drivers.
  `project_100` excludes ownership changes from project metal. `attributable` takes quantities already
  scaled by the preparer, requires both `opening_ownership_share` and `closing_ownership_share`, and needs
  a cited `ownership_change` driver when interests differ. Both views show dated price deck references.
  `replacement_net_excluding_transactions` divides signed additions excluding acquisition, divestment
  and ownership drivers by absolute mined depletion. It retains adverse revisions. The ratio is null
  without depletion or a declared basis. Legacy inputs keep their original net and gross measures.
  This single-metal calculation makes no issuer KPI, gold-equivalent or QP determination.
- DESIGN (bd-xoot). The optional internal reserve review in [the example](../../tests/decisions/reserve_price_change.toml)
  binds `price_as_of` and `statement_available` to ISO dates. Each `[[price_revision]]` names the statement deck,
  metal, positive revision, effective and availability dates, currency, unit and exact price. Revision 1 is the
  declared original for each metal. Versions are scoped to one metal. The highest revision both available and
  effective at the cut wins. Prices are assumed USD per `toz`, `lb` or `t` with at most four decimal places.
  Optional `fx_date` must equal the effective date. Each domain must have consistent FX dates within each
  of the original and revised price sets. There is no currency conversion.
- DESIGN (bd-m23m). `render::evaluate_render_worksheet_at` accepts an optional price review date.
  It must lie from `statement_available` through `price_as_of`, inclusive (`FMINE-REF-110` outside).
  A date without a price review returns `FMINE-REF-105`. Omitting the date uses the declared cut.
  Only revisions available and effective by the selected date can affect the price dependencies.

## 3. Outputs
- Canonical `FMNE` v1 frames (`CPAC` for `CompetentPersonAct`, `ESTM` for `EstimateStatement`, `RSLG` for ledger versions, `RSRF` for roll-forward reconciliations) and BLAKE3 content digests.
- [`rollforward::StatementReconciliation`]: exact opening/closing metal totals, canonical sorted drivers, exact per-driver-kind subtotals (`BTreeMap<RollForwardDriverKind, ExactRatio>`), exact net change, and permutation-invariant BLAKE3 digest.
- Exact reserve replacement ratios ([`rollforward::compute_reserve_replacement`]) under named definitions (`NetAdditionsOverDepletion`, `GrossAdditionsOverDepletion`).
- Authority-ledger reads: [`ledger::current_statement`], [`ledger::current_cp_act`], and [`ledger::statement_history`].

## 4. Invariants
- DESIGN (INV-013). A price component is a parent of the reserve inputs in every domain containing that metal
  in a primary row, co-metal or cut-off. DD&A, impairment and Tier One inputs depend on that reserve basis.
  A new version invalidates those descendants even at an unchanged price. The original statement stays intact.
  `price_fallback = "statement_only"` permits historical comparison only. A price review always counts as
  internal sensitivity under G-HALL-5.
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
- Exact significant-digit and fixed-decimal renderers (`render.rs`, `BD-293`, `PO-HALL-1`) support `1..=18` significant digits and `0..=12` decimal places on exact scaled rationals down to `10^-36` without floating-point arithmetic.
- Bitemporal `OwnershipRef` / `OwnershipTimeline` and `TenureClaim` `G-HALL-6` evaluation (`ownership.rs`, `BD-294`) operate on Gregorian `DateYmd` intervals with exact 100% conservation of equity, economic benefit, and capex funding shares.

## 9. Oracles
- Exact algebraic identities for `PO-HALL-2`: `opening + Σ(drivers) == closing` and `Σ_i φ_i == v(all_new) - v(all_old)` across all `24` (`4!`) factor permutations and `200` seeded random `PhiloxStream` roll-forward reconciliations.
- Pueblo Viejo February 2026 published Reserves (p.213) and Resources (p.208) two-significant-digit tables reproduced cell-for-cell from unrounded internal multi-metal rows (`BD-293`, `PO-HALL-1`, `E251`, `E252`, `E261`, `E262`).
- Five canonical real-world public ownership/tenure fixtures (`BD-294`, `G-HALL-6`): Veladero 2017 mid-year 100% -> 50/50 split & marketing agent (`E273`), Porgera 2011 -> 2023 reset / Q2–Q3 2024 label conflict / SML expiry & refusal (`E293`, `E296`, `E425–E432`, `E468–E469`), Reko Diq funded vs free-carried capex conservation (`E302–E303`), Pueblo Viejo Naranjo ungranted permit (`E269–E270`), and Kibali 2029/2030 permit expiry vs 2043 LOM (`E245`, `E444`).
- Negative controls: non-zero closure gap (`FMINE-REF-101`), unit/stage mismatch (`FMINE-REF-105`), missing/uncovered `CompetentPersonAct` (`FMINE-REF-304`), non-public/sensitivity render (`FMINE-REF-301`), S-K 1300 missing cut-off (`FMINE-REF-109`), tampered canonical frame (`FMINE-REF-505`), and `reserves_law` commit refusals.

## 10. Known gaps
- DESIGN. The worksheet declares the statement and revision history. This checks the supplied price dependencies,
  without authenticating the history or rerunning mine plans, economic cut-offs, accounting or reserve decisions.
- Live pilot QP disposition acceptance (`GATE-HALL-03`) and Strata `DeclaredOk` 1-day independent replay (`GATE-STRATA-G5` = `GATE-HALL-02`, `BD-269`) require human pilot evidence and upstream Strata estimators (`BD-240`); synthetic harness runs verify the replay pipeline and explicitly cannot satisfy `GATE-HALL-03`.
- `fuzz/fuzz_targets/reserves_wire.rs` exercises all four Hallmark wire formats (`CPAC`, `ESTM`, `QPDP`, `RSLG`) with canonical round-trip checks and `Decoder::remaining()` pre-allocation guards across `register.rs` and `replay.rs` (`test_qpdp_decode_canonical_refuses_hostile_oom_unresolved_count`; 10 s release+debug-assertions smoke: `507,674` runs, `cov 500`, `ft 815`, `29 MiB` peak RSS, `0` findings); 24 h `PO-PORT-1` soak remains open under `bd-197`.
- Public-lane Barrick 2019–2025 reserve roll-forward fixture verification (`GATE-HALL-01`) belongs to `fmine-verify` / M1 public assurance.

## 11. Public API
- DESIGN. `RenderWorksheetReport::price_dependency(domain, input)` returns the price dependency Claim ID for
  `reserve_inputs`, `dda_basis`, `impairment_headroom` or `tier_one_screen`. An unreviewed or absent input
  returns `FMINE-REF-201` and a superseded basis returns `FMINE-REF-502`. These IDs establish price lineage only.
- `RESERVE_DISCLOSURE_CLAIM`, `ReservesError`
- `register::{ExactRatio, MetalUnit, ExactQuantity, DryTonnes, DateYmd, SnapshotTriple, StatementKind, ResourceClass, ReserveClass, ClassificationLabel, SourceKind, ProcessRoute, PointOfReference, MetalStage, ProcessInventoryInclusion, ResourceInclusion, QpRelationship, Item22Treatment, CoMetalEntry, CutoffSpec, StatementRow, ClassificationDecision, CompetentPersonAct, EstimateStatement, IssuerReserveRow, verify_statement_cp_coverage, guard_public_render, guard_no_software_classification}`
- `ledger::{KEY_PREFIX, ReservesRecordKind, ReservesRecord, ReservesVersion, ReservesChange, record_key, parse_key, encode_version, decode_version, delta_ops, batch_for, reserves_law, commit, current_statement, current_cp_act, statement_history}`
- `rollforward::{RollForwardDriverKind, RollForwardDriver, ReserveReplacementDef, FactorSpec, StatementReconciliation, reconcile_statements, compute_reserve_replacement, shapley_decompose_factors, ROLLFORWARD_WORKSHEET_SCHEMA, RollForwardWorksheetReport, evaluate_rollforward_worksheet}`
- `render::{RENDERED_TABLE_TAG, RENDERED_TABLE_VERSION, DRAFT_STANDARD_BANNER, RoundingMode, NumberRounding, TableRoundingRule, DisclosureCode, RenderLane, OwnershipBasis, TableRenderSpec, RenderedMetalCell, RenderedRow, RenderedSubtotal, RenderedTable, format_exact_sig_figs, format_exact_decimals, format_exact_number, render_statement_table, RENDER_WORKSHEET_SCHEMA, RenderWorksheetReport, evaluate_render_worksheet}`
- `ownership::{OWNERSHIP_TAG, TENURE_ASSESSMENT_TAG, HolderKind, InterestBasis, OwnershipInterest, ControlBasis, OfftakeArrangement, OwnershipRef, OwnershipTimeline, SeriesOwnershipSegment, OwnershipConflictState, check_document_ownership_conflict, RenewalState, TenureClaim, TenureFlagKind, TenureFlag, TenureAssessment, evaluate_tenure_g_hall_6}`
- `support_pack::{SUPPORT_PACK_TAG, SUPPORT_PACK_VERSION, CAVEAT_MARGIN_SENSITIVITY, CAVEAT_PRODUCTION_VOLUME_STATIONARITY, ProductionPeriod, HeuristicPolicyTriple, VariogramParticleProb, SimulationHeuristicCheck, HypothesisMetalShare, DomainReconciliationSummary, DomainSupportMetrics, SupportPackLane, ClassificationSupportPack, RenderedSupportPack, refuse_metric_threshold_classification}`
- `replay::{QP_REPLAY_REPORT_TAG, QP_DISPOSITION_TAG, REPLAY_FRAME_VERSION, QpReplayInput, QpReplayReport, replay_from_snapshot_triple, ReviewerKind, QpDispositionVerdict, UnresolvedIndexEntry, QpIndexDisposition}`

## 12. Proof obligations
- `PO-HALL-1` (`BD-293`): `bd_293_pueblo_viejo_render::test_bd293_pueblo_viejo_2026_reserves_and_resources_two_sig_digit_render`, `bd_293_pueblo_viejo_render::test_bd293_renderer_guards_g_hall_2_3_4_5_and_po_hall_1_sensitivity`, `render::tests::test_exact_sig_figs_and_decimals_edge_cases`.
- `PO-HALL-2` (`BD-222`): `po_hall_2_rollforward::test_po_hall_2_shapley_and_reconciliation_exact_and_permutation_invariant`, `po_hall_2_rollforward::test_po_hall_2_seeded_property_200_reconciliations_exact_and_order_independent`, `po_hall_2_rollforward::test_po_hall_2_refuses_closure_gap_unit_mismatch_and_zero_depletion`, `po_hall_2_rollforward::test_g_hall_3_cp_act_ledger_law_inv_002_and_g_hall_5_guards`.
- `PO-HALL-3` / `GATE-HALL-03` (`BD-224`): `bd_224_qp_replay::test_bd224_independent_qp_replay_bit_identical_and_tamper_refusals`, `bd_224_qp_replay::test_bd224_gate_hall_03_pilot_qp_disposition_refuses_synthetic_reviewers`, `fmine-verify::qp_replay_bd_224::test_bd224_offline_auditor_cas_segment_cert_and_qp_replay_end_to_end`.
- `G-HALL-1` / `G-HALL-5` (`BD-223`): `bd_223_support_pack::test_bd223_support_pack_renders_without_class_labels_and_is_deterministic`, `bd_223_support_pack::test_bd223_g_hall_1_class_smuggling_g_hall_5_internal_inventory_and_conservation`.
- `G-HALL-6` (`BD-294`): `bd_294_ownership_tenure::test_bd294_veladero_2017_bitemporal_split_and_marketing_agent`, `bd_294_ownership_tenure::test_bd294_porgera_ownership_reset_document_conflict_and_sml_tenure`, `bd_294_ownership_tenure::test_bd294_reko_diq_funded_and_free_carried_exact_conservation`, `bd_294_ownership_tenure::test_bd294_pueblo_viejo_and_kibali_tenure_g_hall_6_flags`.
