# CONTRACT.md — `fmine-claim`

## 1. Purpose
The universal Claim and the checks around it:
- `Claim<T>` holds a value with its representation, support, additivity, evidence class, epistemic status, knowledge state, confidentiality label, UU terms, parents and anchors. Its id is a hash of a canonical body (§8.1, BD-040). Its colour is computed, never set.
- `Confidentiality` and `LabelRegistry` give the label lattice (§31.1, INV-007).
- `compose_binary` derives a claim from two parents without raising class, state or colour (NL rules, BD-042).
- `ClaimDag` is an in-memory provenance index. It propagates staleness (BD-046, INV-013) and checks G-DISC's evidence clauses.
- `dag::TemporalGraph` checks a root's temporal ancestry at an availability cut, and `dag::replay` replays a generator through a guarded read view (BD-344).
- `reliance` is the issued-output journal. It keeps the integrity of issued bytes apart from permission to reuse them now (BD-347).
- `forecast_journal` is the forecast-operation journal codec, independent of reliance's business ledger (BD-047).
- `inspection` renders checked public Claim metadata and diagnostic guard outcomes for source and derived
  evidence. Domain value codecs and interpretation remain with the caller (BD-040, BD-115).
- `render` (`BD-052`, plan §30.5) renders checked `FmClaimRow`s in `level1`, `markdown`, and multi-row FM tables
  with G-EXEC numeric suppression, clickable `fmine:clm_...` links, plain-sentence executive summaries, and the
  `INV-002` `NO_CLAIM_BANNER`.
- `refclass` (`BD-050`, plan §9.3, `GATE-PLUMB-E4`) parses `registries/refclass.toml`, enforces zero ε without a
  registered `REFCLASS-` record (`EpsilonContamination`), provides `BitwisePortable` moment-matched Huber
  ε-contamination (`GB-32`), and guards `G-DISC` against unverified reference classes and unverified ancestors.
- `origin` (`BD-352`, plan §7.1–§7.3, `E692`, `E698`) tracks explicit `OriginId`s and typed dependence relations
  (`OriginRelation`, `RelationStatus`) with an exact block-GLS batch-bias measurement kernel (`σ_b² + σ_ε²/n`),
  reprint collapse, conservative `ρ = 1` unknown-dependence handling, separate rounding vs. measurement intervals,
  and supersession history retention.

It does no I/O. Storage, locking and key custody belong to the callers in `fmine-io` and `fmine-cli`.

- **Crate:** `fmine-claim`
- **Layer:** S0
- **Subsystem:** Plumb
- **LOC budget:** 16,000 planned / 18,000 ceiling
- **Allowed Module Families:** `["claim", "dag", "label", "uu", "reliance", "forecast_journal", "inspection", "render", "representation", "refclass", "origin"]`

## 2. Inputs
- **`Claim::new`** takes 13 arguments: metric key, value, canonical value tag, representation, support, additivity, evidence class, epistemic status, knowledge state, label, UU terms, parents and anchors. It takes the evidence class and parents as given. Nothing checks that they agree. `stale`, `calibration_failed` and `supersedes` start false or `None`. They are `pub` fields that callers set afterwards.
- **What the id hashes.** `claim_id` is `clm_` and the first 16 bytes of BLAKE3(`clm_` ‖ body). The body is a `CLM1` frame over metric key, value tag, evidence class, epistemic status, knowledge state, label, parents and anchors, in that order. Unstamped Claims use schema 2. Explicitly stamped Claims use schema 3 and append physical start/end, collection and availability as signed i64 nanoseconds, followed by the record cell string, u64 sequence, i64 wall clock and time-evidence tag. The tags are host-synced 0, NTP-bounded 1 followed by u32 maximum skew in milliseconds, and offline-uncertain 2. Representation, support, additivity, UU terms, `supersedes`, `stale`, `calibration_failed` and the value itself remain outside this encoding.
- **`Claim::with_temporal_stamp`** consumes a Claim and a validated `QuadTemporalStamp`. It checks the original identity and requires a named authority cell. A new or changed attachment produces a schema-3 identity with `supersedes` pointing to the prior Claim. An identical attachment is idempotent. `temporal_stamp()` exposes a shared reference. The source supplies and authenticates its chronology.
- **Labels.** `LabelRegistry::{venture, wall}` hand out ids and refuse malformed, duplicate or unregistered ones (`LabelError`). Any caller can build a registry, so it is not a trust root. The deployment builds its own.
- **`compose_binary`.** Two claims, the derived value and its tag, a representation, a support, an additivity class and the `IntervalOp` the colour composes under.
- **`dag::TemporalGraph::new`.** `TemporalNode { id, kind, parents, availability, recorded_at }` values. `check` takes a root and a `ConeCut { decision_ns, anchor }`.
- **`dag::replay::verify_replay`.** A graph, root and cut, a `ReplayStore` of canonical bytes under their content ids, and a generator closure.
- **`reliance`.** Journal records as values or bytes, a `Header` (the owner policy), a `ReleaseCapability` proved from the release key, and a `TrustContext` holding an exact head pin and a `TrustedTime`. The runtime supplies the last two. They are never decoded from the journal.
- **No files.** It reads no files or registries.
- **`inspection`.** A Claim, a category and caller-encoded JSON for its typed value; the diagnostic view also
  takes the domain's interpretation text. The caller must bind the typed value to its canonical value tag.

## 3. Outputs
- **`Claim<T>`**, with `canonical_body()` bytes and `color() -> Result<Color, Refusal>`.
- **`inspection::{public_json, public_inspection}`** return deterministic public JSON after checking export
  clearance and canonical identity. `PublicInspection` retains the canonical body, ancestry, source anchors,
  UU terms and recorded guard results; it establishes neither complete ancestry nor decision authority.
  Stamped Claims also expose every timestamp component and the complete record clock evidence in
  `temporal_stamp`. Unstamped Claims retain their prior JSON encoding.
- **`compose_binary -> Claim<R>`.**
  - Class: the meet of the parents' classes, with `ModelledCalibrated` demoted to `ModelledUncalibrated`
    and `Transferred { Inside }` to `Transferred { NotAssessed }` (NL-4). The derived family has no own
    calibration or applicability record, even when support is unchanged. Other classes stay at their meet.
  - Epistemic status and knowledge state: the `and` of the parents'.
  - Colour: the parents' colours composed under `op`, capped at `Estimated` by the NL-4 class demotion,
    or none when either parent has none. Measurement and nonforecast `Derived` validation remains admissible.
  - Label: the join of the parents' labels.
  - `stale` and `calibration_failed`: the OR of the parents'.
  - UU terms: the left list, plus the right's terms with a new `scenario_id`.
  - Anchors: the union of both parents' anchors.
  - Parents: `[left, right]`.
  - The new computation requires its own explicitly supplied chronology. Parent IDs retain their bound
    timestamps. Evidence downgrade and confidentiality taint preserve the existing Claim's stamp.
- **`ClaimDag`.** `is_stale` answers. `invalidate_and_propagate` returns the sorted affected ids, including an absent root.
- **`CheckedCone`**, or `ConeError`. The cone holds the root, cut, nodes, availability times, anchor marks and a digest. Only `TemporalGraph::check` can build one.
- **`ReplayCertificate`**, or `ReplayError`. Its fields are private. It binds the root, cut, cone digest, output digest, and the full and guarded read and run receipts.
- **`RelianceLedger`.**
  - It gives the head, records, issuances and copies, and recall by revision, Claim or their union.
    The union preserves journal order and distinct issuance receipts for identical artifact bytes.
  - `check` returns `RelianceCheck { status, current_reuse_allowed, as_of_ns, status_cut_ns }`, where `status` is `Current`, `Withdrawn`, `Superseded` or `Unknown`.
  - `gate_current_reuse` returns `Ok` or a refusal.
  - `append` returns the new `JournalRecord`.

## 4. Invariants
**Claim identity and colour.**
- The body bytes and ids of two claims equal known answers. The answers come from `scripts/oracle/claim_body_known_answers.py`, whose BLAKE3 port passes the official vectors first: `test_canonical_body_and_claim_id_golden`.
- A write to any hashed field is refused by `check_id`, and by `ClaimDag::insert`, which then stores nothing. A write to an unhashed field is not detected: `test_edited_claim_is_refused_and_unhashed_fields_are_not`.
- DESIGN (bd-g507). `test_stamped_claim_has_independently_pinned_schema3_bytes_and_identity` checks a
  hand-specified little-endian stamp against the independent Python CRC32C/BLAKE3 oracle. The existing
  schema-2 known answers are retained. `test_every_stamp_field_changes_identity_and_rejects_mutation`
  covers each timestamp component, record reference and clock-evidence field, stripped timestamps,
  malformed record cells and attempted resealing of an already-mutated Claim.
- DESIGN (bd-g507). `test_claim_supersession_keeps_its_stamp_and_composition_requires_its_own` covers
  taint, evidence downgrade and derived output chronology. `inspection_exposes_all_identity_bound_stamp_fields_when_present`
  exercises complete timestamp rendering and mutation refusal.
- `downgraded` never raises a class. A changed claim gets a new id, and its `supersedes` names the old one: `test_downgraded_supersedes_and_never_raises`.
- DESIGN (bd-042). `with_regime` attaches a regime and dataset to a claim with no parents. `project_color`
  applies the evidence-class cap. Claims with parents retain their inherited basis, including the
  intersection of validity ranges and both dataset identities. Tested by
  `test_with_regime_keeps_a_validated_basis_only_for_a_class_that_may_stand_on_one` and
  `test_regime_attachment_preserves_parent_linked_evidence`. The basis stays private
  (`compile_fail,E0616` doctest on `Claim`).
- DESIGN (bd-wiaq). A malformed basis used for projection refuses with `FMINE-REF-205`, including on
  derived claims. Rendering identifies the refused colour and failed calibration.
- An `Assertion` and a failed calibration have no colour, and the refusal passes to what they feed. A stale claim shows at most `Estimated`: `test_assertion_failed_calibration_and_staleness_never_show_a_strong_colour`.

- **Composition.**
  - One worked example covers class, state, status, label, UU terms and colour: `test_nl1_to_nl8_non_laundering_composition`.
  - `test_random_claim_dags_nl1_nl2_nl5_100k` builds 100,000 random binary trees of 2 to 6 leaves.
  - `test_gate_plumb_e1_nl1_to_nl8_100k_dags` (`GATE-PLUMB-E1`, `PO-PLUMB-1`) builds 100,000 seeded Philox DAGs with shared ancestors (diamonds), sampling all 9 evidence classes, all 9 knowledge states (`Known`..`NotApplicable`), 8 confidentiality lattice points (`NL-7`), random `attest(...)` calls (`NL-3`), `CalibrationScore` (`NL-8`), and both no-fallback absorption and `DeclaredFallback` bounds (`NL-6`), asserting zero violations and positive non-vacuity counts.
  - Dedicated law tests: `test_nl3_attestation_is_strictly_orthogonal`, `test_nl4_model_and_transfer_calibration_do_not_cross_derivation_or_support`, `test_nl6_refusal_absorption_and_declared_fallback_bounds`, and `test_nl8_calibration_score_formula_and_refusals` (plus `compile_fail,E0451` preventing hand-entered `CalibrationScore`).

**Labels.**
- Join and `leq` satisfy the semilattice laws, checked exhaustively: `test_join_semilattice_laws_exhaustive`.
- Distinct walls, and distinct ventures, are incomparable: `test_distinct_walls_and_ventures_are_incomparable`. `<` does not compile (the `compile_fail,E0369` doctest in `label.rs`).
- The registry admits only well-formed, unique ids: `test_registry_admits_only_well_formed_unique_ids`.
- Public and internal labels encode as the old one-byte tiers 0 and 1, so no older claim id moves. Any other label is tag 5, then its ventures and walls: `test_encoding_keeps_old_bytes_and_separates_sets`.
- The export check refuses a reader the label is not within: `test_confidentiality_lattice_and_export_guard` and `test_two_venture_composition_refuses_a_single_venture_reader`.
- A claim's label is private. `confidentiality()` reads it, and `taint` only raises it: a lower or equal label changes nothing, and a higher one reseals the id and records the old id in `supersedes`: `test_taint_only_raises_and_reseals_the_id`.
- Over 20,000 seeded random `compose_binary` DAGs with random taints, each node's label is its parents' join, no taint lowers a label, and the root carries every leaf's label. A reader missing any one of the root's ventures or walls is refused: `test_random_claim_dags_never_lower_a_label_inv_007` (`INV-007`).

**Support and additivity.** `verify_support_compatible` refuses unequal supports, and `verify_unweighted_additive` refuses any class but `ExtensiveAdditive`: `test_support_and_additivity_guards`.

**Provenance index.**
- Staleness reaches every descendant: `test_claim_dag_staleness_propagation`.
- Invalidation survives arrival order and replay. The test covers all six arrival orders of a three-node chain, with the invalidation at each of four positions, then replays every body: `test_claim_dag_invalidation_is_monotone_across_arrival_orders_and_replay`.
- A stale parent that arrives late invalidates existing descendants: `test_claim_dag_late_stale_parent_invalidates_existing_descendants`.
- A new identity with `supersedes` invalidates the old one and its dependants, but is not stale itself: `test_claim_dag_supersession_invalidates_old_dependants_without_staling_new_version`.
- Self-supersession refuses before the graph changes: `test_claim_dag_rejects_self_supersession_without_mutation`.
- G-DISC's evidence clauses:
  - `test_g_disc_refuses_assertion_in_provenance`.
  - `test_g_disc_refuses_assumed_in_provenance`.
  - `test_g_disc_refuses_a_weak_class_and_a_parent_it_cannot_see`.
  - `test_g_disc_refuses_stale_claims_and_ancestors_before_root_insertion`.
  - The positive path, with an uninserted root: `test_g_disc_accepts_measured_derived_chain`.

**Temporal cone.**
- A derived node is available at the latest of its inputs' availability and its own `performed_at`. A later declaration may delay that. An earlier one refuses.
- A missing time refuses. No instant is substituted.
- Admission uses the cut's decision time and the anchor's per-cell sequence marks. Wall clocks never order cells.
- The cone digest binds the rules version (`temporal-cone/1`), root, cut, relevant marks and the checked metadata. Unrelated nodes do not change it.
- DESIGN (bd-g507). `verify_claim` binds a stamped Claim's availability and complete `RecordTime` to
  its graph node. A derived node explicitly declares the stamped availability, which `check` then
  compares with its performed time and every ancestor. The existing `DecisionCard::build_as_of`
  path calls both checks. `stamped_claim_binding_requires_exact_availability_and_complete_record_time`
  covers leaf and derived nodes, missing and substituted metadata, the inclusive release boundary
  and a parent released after the declared derived availability.
- Each frontier violation has a shortest root-to-node path, with ties broken by id.
- Tests:
  - `clean_cone_computes_availability_and_retains_exact_cut`;
  - `known_answer_five_hops_catches_exactly_one_nanosecond_of_lookahead`;
  - `future_variogram_exclusion_and_price_deck_are_distinct_frontier_causes`;
  - `diamond_frontier_uses_shortest_path_with_id_tie_break_and_transitive_edges`;
  - `record_visibility_uses_per_cell_sequence_even_when_clocks_run_backwards`;
  - `missing_times_and_backdated_acts_fail_closed_without_substituted_instants`;
  - `missing_parents_duplicates_cycles_and_source_parents_refuse`;
  - `input_order_unrelated_bad_nodes_and_unrelated_anchor_marks_do_not_change_a_cone`;
  - `iterative_walk_handles_a_deep_chain_without_call_stack_growth`;
  - `bounded_dag_property_each_ancestor_leak_has_the_minimal_order_invariant_path`;
  - `claim_binding_refuses_a_mutated_body_or_omitted_canonical_parent`.

**Replay.**
- The store refuses any replacement, even with identical bytes, and a body whose content id differs.
- The generator runs against a full view and a guarded view. Both runs must give the same output bytes and the same ordered read receipts. Every read must lie in the root's declared ancestry. A denied read fails the replay even if the generator swallows the error.
- The guarded view reuses the root cone's successful admission in the same immutable graph and cut. Declared reads use a sorted membership index instead of traversing their ancestry again. Undeclared reads still receive their own temporal check and cannot pass the final ancestry check; ordered receipts and certificate bytes are unchanged.
- Tests:
  - `clean_replay_rebuilds_exact_output_and_binds_actual_payload_reads`;
  - `deep_shared_ancestry_replays_all_payloads_in_requested_order` (12,000 nodes, shared ancestors and repeated reads);
  - `shared_ancestor_admission_does_not_admit_an_undeclared_descendant`;
  - `store_rejects_wrong_body_and_both_identical_and_changed_replacements`;
  - `unrecorded_future_dependency_fails_even_when_graph_and_output_look_clean`;
  - `unrecorded_pre_cut_dependency_is_not_excused_by_matching_replay`;
  - `guarded_reads_check_anchor_sequence_and_missing_ancestor_metadata`;
  - `missing_body_and_bad_root_fail_before_a_certificate_can_exist`;
  - `unequal_outputs_and_unequal_read_traces_both_refuse`;
  - `unrelated_future_objects_do_not_change_successful_replay`.

**Reliance.**
- An issuance binds:
  - the BLAKE3 of the output bytes;
  - its claim ids, which must be sorted and unique;
  - the actual `LedgerAnchor`;
  - the code revision, binary digest and input-manifest root;
  - the lane, label and public taint;
  - the recipient role and purpose.
- Only a public label is accepted. A public-lane issuance must carry public taint.
- Withdrawal and supersession apply to the output digest across all its copies. Reissue cannot resurrect it. A replacement must already be issued and current, and cannot form a cycle.
- `check` returns `Unknown` when:
  - there is no trusted time;
  - there is no pin, or the pin is not the exact head;
  - the clock's uncertainty exceeds the header's skew bound;
  - the clock reads before the status cut;
  - the cut is older than `max_status_age_ns`, counting both the reader's and the header's uncertainty;
  - the as-of time is in the future.
- An as-of check never allows current reuse.
- `append` needs the capability for this header, and an entry time equal to the runtime's time within the skew bound.
- `replay` checks the previous-line hash, non-regressing times, the owner role and the size bounds.
- Tests:
  - `withdrawn_current_reuse_refuses_while_original_bytes_and_anchor_still_verify`;
  - `offline_stale_future_and_replayed_status_never_become_current`;
  - `replacement_must_exist_and_cannot_form_a_cycle_or_resurrect_either_output`;
  - `capabilities_clock_and_affected_claims_are_checked_before_mutation`;
  - `exact_recall_keeps_recipient_copies_and_distinct_builds_of_identical_bytes` (96 copies);
  - `bounded_codec_preserves_all_bindings_and_tampering_does_not_create_trust` (32,273 claim ids).
- `IssuanceRecord::digest()` identifies the exact issuance, including its producer and recipient metadata; `RelianceLedger::issuance(id)` selects that record through an index rebuilt during replay. Selecting by output digest alone cannot identify which producing revision a forwarded copy belongs to. The index adds no durable fields and does not change any canonical frame or existing digest.

**Forecast journal (BD-047).**
- `forecast_journal` defines opaque forecast-operation records independently of reliance's business ledger. `FJR1` schema-1 FMNE frames bind a sequence, previous exact-line BLAKE3, observed Unix nanoseconds and either a genesis header or exact UTF-8 operation text. Genesis has sequence zero and a zero previous digest.
- The immutable header names the cell and its declared clock-skew bound. Canonical lowercase hex plus LF is the on-disk line; CRC32C and exact re-encoding detect malformed frames.
- Replay checks contiguous sequence, one genesis, nondecreasing observed time and checked earliest/latest clock bounds. Limits are 64 KiB per operation, 256 bytes per cell id, 100,000 records and 64 MiB of encoded journal lines. It does not parse the operation's business schema.
- Tests: the BD-047 direct codec tests retain exact multiline UTF-8 operation text, check frame field order and line-head hashing, mutate every byte, and reject noncanonical hex, truncated frames, bad chains and oversized inputs.

## 5. Refusals
- **`FMINE-REF-102`** (support mismatch; exit 3), from `verify_support_compatible`.
- **`FMINE-REF-103`** (non-additive average; exit 3), from `verify_unweighted_additive`.
- **`FMINE-REF-107`** (undeclared unit, basis or time zone; exit 3), from `reliance`, for malformed or out-of-bound input. The code is the nearest, not an exact fit.
- **`FMINE-REF-110`** (temporal cone violation; proposed, exit 3), from `ConeError::refusal` and `ReplayError::refusal`. It covers inadmissible or incomplete ancestry, backdated availability, a cycle, a broken claim binding, an undeclared or denied read, and unequal replays.
- **`FMINE-REF-201`** (no claim in domain; exit 3), from `reliance`: an unissued artifact, or an affected claim the artifact does not hold.
- **`FMINE-REF-202`** (not observable; exit 3):
  - from `ClaimDag::guard_disclosure_export`, when the claim or an ancestor is stale, including an invalidation recorded before the body arrived;
  - from `gate_current_reuse`, when current reuse is not allowed;
  - from `reliance`, for reissuing a withdrawn or superseded output, or naming a replacement that is not current.
- **`FMINE-REF-204`** (unbudgeted unknowns; exit 3), from `verify_uu_slot_for_decision`: a status other than `KnownKnown` with no UU term.
- **`FMINE-REF-205`** (calibration required; exit 3), from `Claim::color`: a failed calibration, or an unreviewed `Assertion`. §8.4 has no code for the second, so this is the nearest.
- **`FMINE-REF-301`** (MNPI wall; exit 7):
  - from `verify_export_clearance`, for a wall the reader lacks, or internal data going to a public reader (§8.4 has no code for the second);
  - from `reliance`, for an issuance whose label is not public, or a public-lane issuance without public taint.
- **`FMINE-REF-302`** (venture wall; exit 7), from `verify_export_clearance`: the reader covers every wall but not every venture.
- **`FMINE-REF-304`** (missing human token; exit 7):
  - from `guard_disclosure_export`, for a class outside {Measured, Derived, ModelledCalibrated}, an `Assumed` or `Assertion` in the provenance, or a parent the index does not hold. §8.4 has no G-DISC code.
  - from `reliance`, for a wrong release key or role, or an append without the runtime's time.
- **`FMINE-REF-502`** (stale anchor; exit 6), from `reliance`: a broken chain, a codec failure, or a time that regresses.
- **`FMINE-REF-505`** (digest mismatch; proposed, exit 8), from `RelianceLedger::verify_artifact`: the bytes do not hash to the issued digest.
- **`FMINE-REF-507`** (frozen record mutation; proposed, exit 6):
  - from `Claim::check_id`, `ClaimDag::insert` and `guard_disclosure_export`, when the id does not name the current body;
  - from `insert`, for a self-supersession;
  - from `ReplayStore::insert`, for a replacement or a body whose content id differs;
  - from `reliance`, for a forbidden replacement or issuance change.
- Forecast journals use `107` for invalid bounded fields/time arithmetic and `502` for noncanonical bytes, malformed chains, incomplete tails and regressing observed time. Forecast semantics retain their own refusals.

`docs/adr/ADR-REFUSALS-01.md` proposes 110, 505 and 507. It asks the owner to confirm 301 for internal data, and leaves G-DISC's code open (`bd-306n.3`). It does not list this crate's other nearest-code uses: 107 in `reliance`, 205 for an `Assertion`, and 304 for G-DISC.

## 6. Determinism class
- **`src/reliance.rs`** states BitwisePortable in its first doc line. It is not in the `//! Determinism: <class>` form that `xtask check-det` parses, so the check does not see it. The file uses no floating point.
- **`src/lib.rs`, `src/label.rs`, `src/dag.rs` and `src/dag/replay.rs`** have no header. An S0 crate needs none: `check-det` requires one only in K and E layers.
- **Ids and digests** are canonical codec bytes under BLAKE3. Times are `i64` nanoseconds. Ordered maps and sorted vectors fix every traversal and diagnostic. `dag.rs` uses hash maps only as lookup tables.
- **Floats** appear only in `UuTerm::downside_exposure_usd_m` and the infinite dispersion of a stale colour. Neither is hashed.

## 7. Evidence class of outputs
- **The crate assigns no class from data.** `Claim::new` takes the caller's class. `compose_binary` gives the
  parents' meet with the NL-4 calibration/applicability demotions in §3, and `downgraded` can only lower one.
- **Colour** comes from `fmine_evidence::color::project_color`, over the class and the anchor basis, capped at `Estimated` when stale.
- **The other outputs carry no evidence class.**
  - A `CheckedCone` says the supplied metadata was admissible at the cut, not that it is complete or authentic.
  - A `ReplayCertificate` says two mediated runs matched.
  - A reliance `Current` says the journal, under an exact pin and a trusted time, records no withdrawal or supersession. It says nothing about whether the output is right.

## 8. Validity domain
- **`ClaimDag` is in memory only.** It has no durable format and does not authenticate the unhashed `supersedes`. `insert` does not check for cycles. A cycle would need a claim to name a descendant's id among its hashed parents. Visited sets stop every walk.
- **G-DISC passing is necessary, not sufficient.** Evidence and `RefClass` clauses (`GATE-PLUMB-E4`) are enforced on the claim and its DAG provenance; human authority attestation (`ClaimAuthority::Attested`) is carried on `Claim` and enforced by downstream disclosure sign-off gates.
- **Support compatibility is exact equality**, including composite length and SMU dimensions. There is no change-of-support model.
- **The temporal check covers supplied evidence.** It does not authenticate clocks or prove that the parent lists are complete.
- **Replay proves only reads through `ReplayView`.** Captured values, external I/O and cached results are out of its reach. Content-id checks cover the encoded bytes only. A `Claim` body commits its value tag, not its value.
- **Reliance bounds.**
  - 4 MiB a frame and 64 MiB in all.
  - 100,000 records, and 100,000 claim ids an issuance.
  - 256 bytes a text field.
- **A self-consistent chain is not authority.** A consumer needs an independently obtained pin of the exact current head.
- **Recall covers only the known issued population.** It sends nothing, and cannot find detached copies.
- **Roles are a closed vocabulary:** `release-owner`, `sponsor`, `reviewer-pool-<n>` and `agent-session:<32 hex>`. There is no name, email or contact field.

## 9. Oracles
- **`scripts/oracle/claim_body_known_answers.py`** gives the claim body bytes and ids. It checks its BLAKE3 port against the official vectors before printing any answer.
- **Hand-built temporal known answers**, such as five hops with one nanosecond of lookahead: `known_answer_five_hops_catches_exactly_one_nanosecond_of_lookahead`.
- **Seeded generated populations.**
  - The random claim trees use a Philox stream.
  - The reliance tests generate 96 recipient and build copies and 32,273 claim ids.
- **No fixture** under `fixtures/`.

## 10. Known gaps
- **The old contract had the wrong registry lines.** It said Bedrock and 14k/16k. The registry says Plumb and 16,000/18,000.
- **The old contract listed a dependency on `fmine-units`.** The crate depends on `fmine-core`, `fmine-evidence` and `fmine-time` only. `workspace_topology.toml` allows the `fmine-units` edge, but it is unused.
- **The old contract named GATE-CLAIM-01 and PO-CLAIM-1 to PO-CLAIM-3.** The plan has none of them. The plan's rows are in Proof obligations.
- **The old contract's "fails closed" claim for composition is false.**
  - It said adding `IntensiveMassWeighted` claims without mass weights, or combining mismatched supports, fails closed with 103 or 102.
  - No `IntensiveMassWeighted` exists. The variant is `IntensiveWeighted`.
  - `compose_binary` calls neither guard.
  - `verify_support_compatible` and `verify_unweighted_additive` have no caller outside this crate's tests.
- **The old contract said "every claim enforces Confidentiality isolation".** It holds only where a caller runs `verify_export_clearance`. The callers are `fmine-public`'s `key/inspect.rs`, `fmine-cli`'s `reliance_binding.rs` and `fmine-metrics`'s recovery tests.
- **Production callers of composition and provenance index.**
  - `fmine-explore::three_part::compose_three_part_endowment_claim` calls `compose_binary`, `compose_binary_with_fallback`, `ClaimDag::insert`, and `ClaimDag::guard_disclosure_export` in production K1 code.
  - Other callers outside this crate are: `downgraded` (`fmine-calib`), `TemporalGraph` (`fmine-cli` forecast provenance and `fmine-decide`), replay certificates (`fmine-decide`), and `RelianceLedger` (`fmine-io`, `fmine-cli`).
- **PO-PLUMB-1 (`GATE-PLUMB-E1`)** is discharged by `test_gate_plumb_e1_nl1_to_nl8_100k_dags` across 100,000 seeded Philox DAGs with shared ancestors covering `NL-1..NL-8` (deterministic Philox stream rather than `proptest` shrinking; self-verified on RCH, independent CI pending).
- **Composition has no output-family calibration admission.** It cannot attach an independently scored
  output-family record or reassessed transfer AOA. Model-derived values remain uncalibrated rather than
  borrowing their parents' scored outcomes. `Claim::new` still trusts explicitly supplied source classes.
- **`Claim::new` trusts the caller's class and parents.** A claim can state `Derived` over an issuer figure. G-DISC catches that only when the issuer figure is a listed parent. A `Derived` claim with no parents passes its walk.
- **The id leaves fields unhashed.** Representation, support, additivity, UU terms, `supersedes`, `authority`, `calibration_score`, `fallback`, `epsilon_contamination`, and the value itself are outside `CLM1` schema 2 so pinned M0 Barrick claim IDs remain invariant. Widening the body moves every claim id and is an owner decision.
- **Universal timestamp admission remains partial (bd-g507).** Explicitly stamped Claims bind their
  chronology in schema 3. Existing source adapters still produce unstamped schema-2 Claims. Their
  migration needs actual source chronology and authority-cell references. Temporal cone checks over
  unstamped Claims still rely on separately supplied metadata.
- **§31.1 writes the labels as a chain.** The product lattice refines it, so two ventures or two walls never collapse into one tier. The owner accepted the refinement on 2026-11-27 (`docs/delivery/DECISION-bd-lf4q-confidentiality-product-lattice.md`).
- **`Claim::new` trusts the caller's label**, as it trusts the class and parents. A claim rebuilt with `Claim::new` can carry a lower label than its parents. Only `compose_binary` and `compose_binary_with_fallback` derive the label from the parents.
- **G-DISC human sign-off boundary.** `GATE-PLUMB-E4` (`RefClass` and unverified-ancestor blocking) is enforced by `ClaimDag::guard_disclosure_export`, while mandatory human attestation sign-off remains a downstream disclosure-gate responsibility. FrankenMining's own public report is not a disclosure and does not call the guard.
- **Three codes are proposed, not active:** 110, 505 and 507.
- **Four nearest-code uses are unconfirmed.** ADR-REFUSALS-01 covers 301 for internal data and leaves G-DISC's code open. It does not list 107 for malformed reliance input, 205 for an unreviewed `Assertion`, or 304 for G-DISC.
- **No `//! Determinism:` header** in four files, and the one in `reliance.rs` is not in the form `check-det` parses.
- **No `claim` or `uu` module.** Those families are the code in `src/lib.rs`.
- **The forecast journal is an integrity format**, not a forecast evaluator, authority service or external timestamp proof. An internally valid prefix cannot prove that no suffix was removed; rollback detection needs an independently retained final-head pin. Operation validity is enforced by the consuming calibration replay.
- **Representation decoder fuzzing:** `fuzz/fuzz_targets/claim_repr.rs` exercises `DistSpec::from_bytes` (`DIST` v1) and `ClaimRepresentation::from_bytes` (`REPR` v1) with canonical round-trip checks and `Decoder::remaining()` pre-allocation guards on `DistSpec::Dirichlet` (10 s release+debug-assertions smoke: `1,336,099` runs, `cov 477`, `ft 719`, `28 MiB` peak RSS, `0` findings); 24 h `PO-PORT-1` soak remains open under `bd-197`.
- **A code comment points at the old layout.** It sits on `canonical_body` in `src/lib.rs` and cites "CONTRACT §2". The hashed-body rule is now in Inputs.

## 11. Public API
- **Claim.** `ClaimId`, `Representation`, `SpatialSupport`, `AdditivityClass`, `UuTerm`, `ClaimAuthority`, `DeclaredFallback`, `CalibrationScore` (`compute`, `score`, `cov80`, `ks_pit`, `is_calibrated`), `RefClassId`, `RefClassStatus`, `RefClassRecord`, `RefClassRegistry`, and `EpsilonContamination`. `Claim<T>`, with:
  - `new`, `value_tag`, `canonical_body`, `check_id`, `temporal_stamp` and `with_temporal_stamp`;
  - `confidentiality` and `taint`;
  - `downgraded`, `with_regime`, `authority`, `with_authority`, `attest`, `with_calibration_score`, `calibration_score`, `fallback`, `fallback_active`, `epsilon_contamination`, `with_epsilon_contamination`, `with_checked_epsilon` and `with_ref_class`;
  - `color`, `verify_export_clearance` and `verify_uu_slot_for_decision`.
- **`refclass`.** `RefClassId::parse`, `RefClassStatus::parse`, `RefClassRecord`, `RefClassRegistry::{parse, get, lookup, len, is_empty, iter}`, and `EpsilonContamination::{none, try_new, from_registry, ref_class, epsilon_bps, epsilon, status, blend_moments}` (private fields, `compile_fail,E0451`).
- **`origin`.** `OriginId`, `BatchGroupId`, `RoundingInterval`, `OriginRelation`, `RelationStatus`, `OriginReading`, `BatchBiasModel`, `RetainedSupersession`, `ResolvedGroupSummary`, `OriginAccountingResult` (with `to_json_log`), and `evaluate_origin_batch_model`.
- **Labels.** `Confidentiality`, with `public`, `internal`, `venture`, `mnpi`, `join`, `leq`, `is_public`, `ventures`, `walls` and `refusal_over`. `LabelRegistry`, with `new`, `venture` and `wall`. `VentureId`, `WallId` and `LabelError`.
- **Free functions.** `verify_support_compatible`, `verify_unweighted_additive`, `compose_binary` and `compose_binary_with_fallback`.
- **Provenance index.** `DagNode`, and `ClaimDag`, with `new`, `insert`, `guard_disclosure_export`, `invalidate_and_propagate` and `is_stale`.
- **`dag`.** `RULES_VERSION`, `NodeKind`, `Availability`, `TemporalNode`, `ConeCut`, `CheckedCone`, `FrontierViolation`, `ConeViolation`, `TimeField` and `ConeError` (with `refusal`). `TemporalGraph`, with `new`, `node`, `nodes`, `verify_claim` and `check`.
- **`dag::replay`.** `ReplayStore`, `ReadReceipt`, `RunReceipt`, `ReplayError`, `ReplayView`, `ReplayCertificate` and `verify_replay`.
- **`reliance`.**
  - Bounds: `MAX_RECORD_BYTES`, `MAX_JOURNAL_BYTES`, `MAX_RECORDS`, `MAX_CLAIMS` and `MAX_TEXT`.
  - Records: `RoleId`, `Header`, `IssuanceLane`, `IssuanceRecord`, `DefectClass`, `Withdrawal`, `Supersession`, `StatusRefresh`, `Entry` and `JournalRecord`.
  - Trust: `ReleaseCapability`, `TrustedTime` and `TrustContext`.
  - Status: `UnknownReason`, `RelianceStatus` and `RelianceCheck`.
  - `RelianceLedger`, with:
    - `from_records`, `head`, `header`, `records` and `status_cut_ns`;
    - `issuances`, `issuance`, `copies`, `recall_revision`, `recall_claim` and `recall_matching`;
    - `verify_artifact`, `replay`, `append`, `check` and `gate_current_reuse`.
  - `issuance(id)` resolves an exact canonical `IssuanceRecord::digest()`, distinct from `copies(output_digest)`.
- **`forecast_journal`.** `Header`, `Entry`, `Record`, `validate_chain` and `decode_journal`. `Record` exposes bounded binary and line codecs, `chain_head` and `time_bounds`; `Header::time_bounds` returns checked earliest/latest instants. The pure codec never obtains a clock or performs filesystem I/O; live timestamps belong to the locked adapter.

## 12. Proof obligations
The plan defines no `PO-CLAIM-*`. The old contract's PO-CLAIM-1 to PO-CLAIM-3 were local labels. Their properties are tested here, under Invariants. The plan's rows that name this crate's work:
- **PO-PLUMB-1** (NL-1 to NL-8 over 10⁵ random provenance DAGs): discharged by `test_gate_plumb_e1_nl1_to_nl8_100k_dags` plus `test_nl3_attestation_is_strictly_orthogonal`, `test_nl4_model_and_transfer_calibration_do_not_cross_derivation_or_support`, `test_nl6_refusal_absorption_and_declared_fallback_bounds`, and `test_nl8_calibration_score_formula_and_refusals`.
  - The plan's "fs-evidence `compose`" is `fmine_evidence::color::compose` here.
- **PO-PLUMB-2** (taint monotone; no Full-basis bytes in Public exports): not discharged here.
  - The label join is monotone, and a claim's label only rises: `test_join_semilattice_laws_exhaustive`, `test_gate_plumb_e1_nl1_to_nl8_100k_dags` and `test_random_claim_dags_never_lower_a_label_inv_007`.
  - A reliance issuance accepts only a public label.
  - The Full-basis taint and the export fuzz are not in this crate.
- **PO-PLUMB-8** (append-only, hash-chained ledger; bit-identical as-of replay): partly discharged.
  - The reliance journal is hash-chained and append-only, and gives as-of status.
  - `dag::replay` requires bit-identical output.
  - The forecast-scoring clause is outside this crate.
- **PO-PLUMB-15** (`Refused` never becomes a number without a declared fallback): discharged at the Claim composition layer by `compose_binary`, `compose_binary_with_fallback`, `test_nl6_refusal_absorption_and_declared_fallback_bounds`, and `test_gate_plumb_e1_nl1_to_nl8_100k_dags`.
- **GATE-PLUMB-E1** (no-laundering proptests 100%): `docs/delivery/GATE-PLUMB-E1.md` (`test_gate_plumb_e1_nl1_to_nl8_100k_dags`, 0 violations across 100,000 DAGs).
- **GATE-PLUMB-E4** (no ε without a RefClass; no unverified reference class on disclosure-facing claims): discharged by `refclass::EpsilonContamination` (`compile_fail,E0451`), `ClaimDag::guard_disclosure_export`, `test_gate_plumb_e4_zero_eps_without_refclass_and_gb32_blend`, `test_refclass_registry_refuses_malformed_and_duplicate_rows`, and `test_gate_plumb_e4_claim_refclass_and_g_disc_blocks_unverified_and_ancestors` (`docs/delivery/GATE-PLUMB-E4.md`).
- **BD-352** (evidence-origin accounting, exact batch-bias variance `σ_b² + σ_ε²/n`, reprint invariance, `E698`/`E692` known answers, and canonical identity): discharged by `origin::evaluate_origin_batch_model`, `test_bd352_worked_example_table_and_reprint_invariance`, `test_bd352_e698_rounding_vs_measurement_and_e692_superseding_and_conflict`, and `test_bd352_unknown_dependence_replicates_reprints_permutation_and_canonical_identity` (paired with sealed-truth empirical coverage proof in `fmine-gen::origin_coverage`).
