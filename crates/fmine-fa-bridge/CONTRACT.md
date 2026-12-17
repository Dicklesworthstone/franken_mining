# CONTRACT.md — `fmine-fa-bridge`

## 1. Purpose
The Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`): enforces the single-channel trunk posting invariant (`I3`) for `ledger_of_record = "erp:<system>"` FA books before any `fa` subprocess command is constructed, and hosts the posting-slot automaton, origin-token issuer, and ERP extract reconciliation matcher. FrankenMining works alongside a miner's ERP and never replaces or writes to it (`§1.5`, `§4.2`). No `franken_accounting` Rust crate is linked here (`§21.3.1`).

- **Crate:** `fmine-fa-bridge`
- **Layer:** V
- **Subsystem:** Bullion
- **LOC budget:** 15,000 planned / 17,000 ceiling
- **Allowed Module Families:** `["aisc_january", "automaton", "client", "cost_activity", "erp_match", "merkle_fold", "mirror", "outbox", "token", "trunk_guard"]`
- DESIGN (bd-ucir). `aisc_january` supplies synthetic example data only under the opt-in
  `synthetic-aisc` feature used by the verifier's development dependency.

## 2. Inputs
- Validated `BookRow` entries from `fmine_registry::books::BooksRegistry` (`franken_accounting/registries/books.toml`, `schema_version = 1`).
- `registries/automata/posting.toml` (`schema_version = 1`), parsed under `fmine_registry::toml_subset`.
- `TrunkChannel` (`BridgePost` or `ErpMirror`) and `TrunkPostIntent` (`book_id`, `period`, `idempotency_key` ≤ 64 bytes per FA `limits.toml`, `intent_path`, `workpaper_digest`).
- `SiteExtractProfile` (`token_column`, `fm_doc_type`), `ReviewedWorkpaper`s, sanitized `SapLine`s (in exact signed integer minor units `i128`; raw SAP personal user fields are dropped on ingest), and optional explicit human `ManualMatchAttestation`s.
- The FA dry run takes a `FinanceBridgeRegion` context, trusted absolute paths to the executable and local book directory, and one exact JSON intent snapshot. The caller supplies the trusted association between the book directory and its registry row.
- DESIGN (BD-215). `FaDaemon::token_bound` takes an explicit operator-issued FA capability
  token path and the executable's `FaBuild` class. The book and token paths must be UTF-8.
  FA reads and validates the token. The bridge forwards only its path.
- Dependencies: `fmine-core`, `fmine-evidence`, `fmine-ledger` (RFC 6962 MMR roots & inclusion proofs for `BD-217`), `fmine-registry`, and `fmine-runtime` for the owned process runner. The allowed same-layer edge to `fmine-io` reuses the bounded JSON reader.

- DESIGN (bd-k9sj). The internal AISC review uses `fmine-object` for the ordered fanout-16
  commitment to certificate inputs. It opens no object store.

## 3. Outputs
- `PostingAutomaton` / `SlotRuntime` / `TransitionLogEntry` / `A1Report` (`automaton` module, `BD-214`): single table-driven `step(state, event)` state transitions, Petri obligation conservation ledger, deterministic BLAKE3 replay digests, and `§26.9 A1` static verification reports.
- `Result<FaCommand, Refusal>` from `plan_trunk_post`: admitted book, channel and key or a typed `fmine_evidence::Refusal`.
- `client::dry_run` returns the single FA v1 `plan` envelope with retained canonical plan bytes in hex, or a typed transport/protocol error or accounting refusal.
- DESIGN (bd-1df7). `client::prepare_external_workpaper` sends a verified external-subledger part to
  `fa --json subledger detail --input -` on a local FA-mode book. It checks the registered book and site
  against the part's key, then binds the reply to the source batch digest, feed, part, date, row and leg
  counts, ordered row source digests, sides and exact minor-unit amounts. The reply carries the native
  Workpaper bytes and FA's document identity for retention and independent review. The executable and
  local book binding are trusted inputs. This operation prepares bytes in memory and makes no book writes.
- DESIGN (bd-g1wx). `PreparedExternalWorkpaper::post_intent` derives the Original entry snapshot
  from the prepared document OID, effective date and split key. It requires explicit additional document
  OIDs, canonicalizes their order and reserves one citation for the Workpaper. The key contains the
  book's native FA accounting period code. Preparation verifies that FA's document commitment and
  book-scoped OID derive from the returned native bytes. `ExternalPostIntent::dry_run` rechecks book and site scope
  and forwards the exact snapshot through the guarded fad client. FA resolves the citations against the
  selected book and checks its retained Workpaper review before emitting a plan.
- DESIGN (BD-215). `ExternalPostIntent::read_back` binds the exact request bytes to the admitted
  Original plan, derives its FA entry VID from the native book, principal and idempotency key, and
  reads that VID through fad. The reply must be at a trunk head of the same book at or after the
  plan snapshot. `EntryReadback` reports absence at that head or a `MatchingEntry` with FA's entry
  digest and recorded sequence. A conflicting proposal is refused. Establishing the original
  plan certificate and authorizing a write require separate evidence.
- DESIGN (BD-215). `ExternalPostIntent::dry_run_via` and `read_back_via` accept the same
  `FaDaemon` endpoint. Both operations use `--token` and `--via fad`
  and uses the configured build's deadline.
- DESIGN (BD-061, §21.1 and §21.6). `client::replay_certified_activity` uses the configured
  FA executable and token to replay an existing retained certificate directly. The caller
  independently selects the exact native book, trunk sequence, period and certificate. The
  bridge accepts only one whole-book activity period, checks posted debit and credit rows
  against the replayed USD totals in exact cents, and retains the exact reply. Pending values
  never enter posted amounts. This obtains account evidence for FA-mode books without
  producing certificates, granting authority, posting, or assigning accounts to cost lines.
- DESIGN (BD-061, §21.6). `cost_activity::evaluate_certified_activity` feeds certified USD
  account activity to the same exact cost engine as a declared worksheet. An independently
  supplied SHA-256 pins the canonical map for that native book, fiscal period and metric Rule.
  Every reported account needs one explicit treatment, including exclusions. Declared
  positive sides preserve signed reversals. Multiple accounts may feed one registered line.
  Cost Claims bind their FA report rows and the approved map, carry at least Internal
  confidentiality, and remain conditional on the map. Sold quantity and any co-product
  allocation come from separate Claims. Caller-supplied cost lines cannot enter this path.
  The confidential `CertifiedCostReceipt` retains the original report, approved map bytes,
  and every account treatment in report order. Explicit map exclusions are visible alongside
  accounts mapped to lines that the chosen metric definition excludes. The exact metric and its
  registered line treatments remain available on the receipt.
- DESIGN (bd-k9sj). `cost_activity::audit::AiscReview::export` checks the retained activity
  response against the caller's independent digest and native coordinate. It evaluates the
  approved map and metric Claims, then compares each debit and credit with the supplied
  movements folded by `fold_slot`. The custodian declares which local book corresponds to
  the native book and classifies the complete inputs. A wall above Internal prevents export.
  This profile requires one calendar month (`YYYY-MM`), one cost slot,
  USD cents, `aisc@wgc-2018` and a sold gold Claim with one source containing the exact
  positive integer ounces as ASCII digits. `export_to` creates a new directory, private on
  Unix, and writes the certificate last. Interrupted writes may leave an incomplete directory.
  The separately retained certificate digest binds every file. The result authorizes no posting.
- DESIGN (bd-m23m). `export_cost` and `export_cost_to` require an explicit definition matching
  the approved Rule. Gold TCC, AISC and AIC use whole ounces in `sold.oz`. Copper C1 and AISC under
  the Barrick Q2 2026 definitions use whole pounds in `sold.lb`. The subject binds metric, ownership
  class and metal. The result digest binds definition, input root, sold unit and exact rate.
  The Q2 2026 issuer gold subjects `internal-tcc-attributable-gold-sold-v1` and
  `internal-aisc-barrick-attributable-gold-sold-v1` require an attributable population.
  The other retained definitions also accept full-project USD and quantities.
  The approved account map binds the Rule and its exact interest. The supplied book and sales
  population must already reflect that interest. No multiplication or allocation takes place here.
  Full-project ASCP v1 is unchanged. Subject `internal-aisc-attributable-gold-sold-v1` uses
  ASCP v2 with two leading i128 values for the reduced positive numerator and denominator of
  the ownership fraction. Other attributed subjects use the same encoding.
  The draft profile remains full-project gold AISC only.
- DESIGN (bd-ucir). `export_calendar_draft` and `export_calendar_draft_to` take an independently
  pinned, unposted FA Original for an explicit calendar year. They match the book, trunk
  snapshot, plan digests, date, fiscal period and idempotency key. This profile admits
  one dimensionless USD leg per account and compares its debits and credits with the fold.
  Its subject is `internal-aisc-calendar-draft-v1`. The custodian pins the entire FA rendering
  including the legs and binary plan. The bridge checks the plan and certificate hashes
  but does not decode a native FA journal or certify a posting. The synthetic January
  capture uses a separate whole-ounce assumption and provides no metal-posting evidence.
- DESIGN (BD-215). `ExternalPostIntent::check_commit_receipt` checks the trusted finance runner's
  exit status and NDJSON acknowledgement against the exact admitted Original plan. It rehashes
  the binary plan and its framed certificate, then checks the receipt's entry identity, both
  digests, same-book trunk coordinate, publication sequence and fresh or replay period.
  `CommitReceipt` retains FA's entry digest and original publication sequence.
- DESIGN (BD-215). `DryRunPlan` exposes the exact FA response bytes and a checkpoint digest
  covering that response and the exact originating intent. The finance runner retains the response
  with an independently trusted digest. `ExternalPostIntent::restore_plan` checks both inputs,
  the registered book scope and the sealed plan and certificate digests. Its result can feed receipt
  verification or readback after restart.
- DESIGN (BD-215). `ExternalPostIntent::commit_reviewed_via` accepts an operator-reviewed checkpoint
  and a token-bound daemon. It checks the checkpoint, Original intent identity and sealed plan and
  certificate before sending the exact plan hex to `fa --json commit --via fad --plan -`. FA owns
  the capability and plan authentication checks. An attempted invocation without a verified receipt
  returns `CommitUnconfirmed` with its cause for readback. No automatic retry or replan occurs.
- DESIGN (BD-216). `outbox::stage_original` writes an FA-mode Original draft to an existing
  operator-controlled Unix directory. The record is an Ed25519 signature followed by the S0 FOUT
  frame. The idempotency key determines its file name. Under an exclusive file lock, exact
  retries sync the existing record or complete its matching prefix. Conflicting bytes refuse.
  Lock contention returns a retryable error for the same key.
  `outbox::load_original` holds a reader lock, verifies the caller's trusted public key and
  book scope, and restores the exact draft for the existing FA planning path.
- DESIGN (BD-216). `outbox::stage_reviewed_plan` verifies the signed Original and binds the
  exact FA plan response to the operator-supplied approved checkpoint. Each checkpoint has its
  own `.fmplan` file under the intent key, so a fresh review preserves prior checkpoints.
  Staging completes a matching partial record and refuses conflicting bytes. After restart,
  `outbox::load_reviewed_plan` selects the trusted checkpoint and revalidates both records
  before returning the Original and plan for readback or explicit review-bound submission.
- DESIGN (BD-216). `outbox::replay_reviewed_plan` reloads the approved checkpoint and looks up
  the exact Original through the configured daemon. A matching entry returns its readback.
  An absent entry permits at most one submission of the same approved plan through the
  token-bound daemon. Readback errors prevent submission. The operation preserves an
  unconfirmed commit response for another reconciliation and never replans or changes the key.
- DESIGN (BD-216). `outbox::replay_reviewed_batch` runs an explicit list of reviewed checkpoints
  for one book in caller order. The whole list must have unique keys in the configured book scope
  before any daemon request. Each item follows the same reconcile-before-submit path. A failure
  returns its zero-based index and the confirmed prefix, leaving the suffix unattempted. A stale
  plan still needs review under its new ledger snapshot.
- Deterministic 12-character RFC 4648 base32 origin `Token`s (`"FM"` + 10 base32 chars = 50 bits of `BLAKE3`) from `issue_token`.
- `Result<MatchReport, Refusal>` from `match_period` / `match_period_with_attestations`. A successful report carries all 10 `MatchState`s, advisory `Proposal`s, explicit `ReversalLink`s, per-account exact `AccountI2` bridges, and structured JSON debug log lines. Its Workpaper count is the number of distinct reviewed records.
- DESIGN (`bd-l7mc.3`, `ADR-ERP-MIRROR-01`). `mirror` plans the one-time go-live `fa migrate import` (`PeriodBalances` + `csv` + column map for locked Historical periods finalized by two humans), monthly balanced mirror entries (`fmine1:<book>:mirror:<cc>:tb:<period>:g<gen>[:p<idx>]`, `<= 64` bytes) split strictly by whole ERP documents (never by account, zero plugs), open-period drift reversal + `g + 1` replacement vs closed-period balanced `Adjusting` delta entries, `I1` `fa assert-balance` (`RegisterEquals` exact; `FA-REF-140` exit 3 writing nothing on `±1` minor unit), certified dimensional TB comparison (`fa tb --period p --dimension k=v --certify`), and NDJSON step/summary logs (`scripts/e2e/fa_sap_mirror.sh`).

## 4. Invariants
- **DESIGN (bd-l7mc.3.1).** The applied ERP mirror retains the plan's currency and exact optional FA
  entity for every generation, including empty periods. Re-extraction requires both to match before
  comparing balances, reversing entries or calculating a closed-period adjusting delta.
- **DESIGN (bd-l7mc.3.2).** Workpaper reconciliation binds the full canonical sanitized extract.
  The original and re-extraction planners require that row binding before attaching matched
  Workpaper citations or returning a re-extraction decision. The existing mirror digest encoding
  and order independence also apply to the reconciled row population.
- **DESIGN (bd-l7mc.3.3).** Both original and re-extraction planning require a nonzero retained
  extract OID and supported limits before returning a decision. Empty reversal references have
  the same matching behavior as absent references, consistent with their shared v2 encoding.
- **DESIGN (bd-l7mc.3.6).** Every original or corrective ERP mirror posting cites the retained
  FA Document OID for each matched Workpaper. The matcher carries the exact reviewed digest for
  token and manually attested matches. The planner refuses missing or zero OIDs and attaches
  no Workpaper citation for an exception or an unconfirmed proposal.
- **DESIGN (bd-l7mc.2.1).** An exact Workpaper replay contributes once to reconciliation.
  The matcher refuses conflicting records with the same book and idempotency key (FMINE-REF-505)
  or distinct records with the same book, period and origin token (FMINE-REF-104) before matching.
- **A1 protocol-automaton checks (`BD-214`, `§26.9 A1`, `PO-BED-4`, `PO-BED-5`, `PO-BED-9`):** every declared state is reachable; no non-terminal state is dead; every non-terminal state has an explicit cancel edge resolving live obligations; `reserved == committed + aborted + live` per obligation kind and path-independent live-obligation sets hold across every reachable state (`0` live on quiescent states); `live_originals <= 1` per slot; `erp` mode never reaches `PlannedAtFa` or `Committed`; and transition logs replay deterministically across 1,000 `PhiloxStream` seeds (`automaton::tests::test_workspace_posting_automaton_passes_all_a1_checks`, `test_erp_mode_refuses_fa_trunk_transitions_and_reaches_matched_or_exception`, `test_1000_seeded_philox_traces_replay_deterministically_and_conserve_obligations`, `test_a1_catches_unreachable_dead_uncancellable_leaky_and_erp_escape_mutations`).
- **Rule I3 (one channel per amount, `ADR-ERP-MIRROR-01`):** for any `BookRow` with `LedgerOfRecord::Erp(_)`, `plan_trunk_post(book, TrunkChannel::BridgePost, intent)` refuses before constructing any `FaCommand` (`trunk_guard::tests::test_erp_book_refuses_bridge_trunk_post_before_any_fa_command`).
- **Mode/channel exclusivity:** `LedgerOfRecord::Fa` accepts `TrunkChannel::BridgePost` and refuses `TrunkChannel::ErpMirror`; `LedgerOfRecord::Erp(_)` accepts `TrunkChannel::ErpMirror` and refuses `TrunkChannel::BridgePost` (`trunk_guard::tests::test_fa_book_bridge_post_planned`, `test_erp_book_mirror_post_planned`, `test_fa_book_refuses_erp_mirror_channel`).
- **Intent/book integrity:** mismatched `intent.book_id != book.book_id`, empty `period`/`intent_path`/`idempotency_key`, or `idempotency_key.len() > 64` are refused before constructing any `FaCommand` (`trunk_guard::tests::test_mismatched_book_id_and_overlong_key_refused`).
- **Origin-token determinism & collision refusal (`bd-l7mc.2`):** tokens depend unambiguously on `"fmine:erp-origin:v1" || idempotency_key || workpaper_digest`, separate `g0` from `g1`, and refuse collisions at issue (`token::tests::test_token_deterministic`, `test_token_g0_g1_differ`, `test_token_collision_refused_at_issue`, `test_token_depends_on_workpaper_digest`).
- **No auto-confirmed proposals, no silent reversal netting, and zero personal SAP user data:** proposals require explicit human `ManualMatchAttestation` bound to `workpaper_digest`; reversals join via `reversed_doc_ref` and preserve `ReversalLink`s; personal SAP user fields are dropped on ingest (`erp_match::tests::test_proposal_requires_person_confirmation`, `test_state_reversed`, `test_worked_example_2027_p03_known_answers`).
- **Exact integer minor-unit I2 identity:** zero floats; every account satisfies `reviewed_minor == matched_minor + proposed_minor + sap_exception_posted_minor + unmatched_residual_minor` (`erp_match::tests::test_worked_example_2027_p03_known_answers`, `test_stripped_token_never_double_counts`).
- **ERP mirror single-channel conservation & `I1`/`FA-ACC-14` (`bd-l7mc.3`):** mirror keys stay `<= 64` bytes; large periods split only by whole balanced ERP documents (never by account, zero plugs); open-period re-extraction drift reverses `g` and replaces at `g + 1`; closed-period drift posts a balanced `Adjusting` delta entry; `I1` (`FA_trunk == ERP_TB`) refuses `±1` minor units with `FA-REF-140` (exit 3) writing nothing (fold digest unchanged); I1 or I2 failure refuses period certification with 2xx `FMINE-REF-207` (exit 3); exit-9 posts return `UnconfirmedReconcileByKey` and never retry blindly; 1,000 Philox-seeded interleavings preserve `I1`–`I3` after every mirror apply (`mirror::tests::test_mirror_key_le_64_bytes`, `test_mirror_split_by_whole_documents_never_by_account`, `test_reextract_open_period_reverses_and_replaces_g_plus_1`, `test_reextract_closed_period_posts_adjusting`, `test_worked_example_rejected_rule_double_counts_412000`, `test_mirror_drop_tokened_lines_mutation_is_caught`, `test_interleavings_preserve_i1_i3_1000_seeds`).
- **FA dry run (BD-215):** passes unchanged intent bytes on stdin to `fa --json post --via fad --intent - --dry-run` with an explicit local book and required daemon transport. Rejects batch intents and mismatched keys before the subprocess. Admits a plan only on exit 0 with the expected event, period and hex key; preserves accounting error data only when its exit agrees with the process. Uses bounded byte capture. The dry run has no write path. There is no ERP write path, network API or linked FA crate.
- **FMT-POST-1 hostile-wire hardening (`BD-217`):** `decode_fmt_post_1` enforces strictly ascending canonical `unit_decimals` keys and bounds row, leaf-proof, proof-path, and summary-leg counts against `Decoder::remaining()` before `Vec::with_capacity` (`merkle_fold::tests::test_fmt_post_1_rejects_oom_counts_and_non_canonical_unit_order`).

## 5. Refusals
- `FMINE-REF-101` (family `1xx`, exit `3`, active): rule `I3` violation when `TrunkChannel::BridgePost` is requested on a `LedgerOfRecord::Erp(_)` book (dedicated 1xx single-channel code is OPEN under `BD-328`).
- `FMINE-REF-104` (family `1xx`, exit `3`, active): origin-token collision at issue in `TokenRegistry` (attribution would be non-identifiable across two Workpapers).
- `FMINE-REF-105` (family `1xx`, exit `3`, active): `TrunkChannel::ErpMirror` requested on a `LedgerOfRecord::Fa` book, or `intent.book_id` does not match `book.book_id`.
- `FMINE-REF-109` (family `1xx`, exit `3`, proposed): empty `period`/`intent_path`/`idempotency_key`/`book_id`/profile fields, malformed origin token, or `idempotency_key` exceeding FA's 64-byte limit (`limits.toml:34-35`).
- `FMINE-REF-107` (family `1xx`, exit `3`, active): non-currency / metal unit supplied to money-only ERP mirror (`FA 41363acb:registries/units.toml`).
- `FMINE-REF-207` (family `2xx`, exit `3`, proposed): ERP mirror period certification refused because `I1` or `I2` failed to close (dedicated 2xx ERP-mirror code OPEN under `BD-328`), or integer minor-unit arithmetic overflow.
- `FMINE-REF-501` (family `5xx`, exit `8`, active): relayed FA refusal (e.g. `FA-REF-140` / `REGISTER_CLAIM_FALSE` on `assert-balance` mismatch).

## 6. Determinism class
`Exact` (`plan §29.2`): pure string/byte validation, BLAKE3 + RFC 4648 base32 encoding, `BTreeMap`/`BTreeSet` ordered aggregations, and exact `i128` integer minor-unit arithmetic; zero floating-point operations and zero hash-map iteration. Every module carries `//! Determinism: Exact`.

## 7. Evidence class of outputs
Command-planning gate (`FaCommand` / `Refusal`) and deterministic reconciliation report (`MatchReport`); does not mint or upgrade evidence classes (`INV-006`). Workpapers remain `Generated` evidence bound by their 32-byte `workpaper_digest`; `Proposal`s are advisory until explicitly attested by a human.

## 8. Validity domain
- Books declared in `franken_accounting/registries/books.toml` (`schema_version = 1`) with fixed `ledger_of_record ∈ { "fa", "erp:[a-z0-9_-]+" }`.
- Idempotency keys in `1..=64` non-whitespace ASCII bytes; origin tokens in `"FM[A-Z2-7]{10}"`.
- Exact integer minor units (`i128`, Debit `+`, Credit `-`).
- Synthetic fixtures only in repository tests (`BK-SYN-USD-IFRS`, `SYN`, `SYN1`, `2027-P03`).

## 9. Oracles
- Known-answer guard matrix in `src/trunk_guard.rs` (`bd-l7mc.1`).
- Known-answer synthetic 2027-P03 worked example (`W1 Matched`, `W2 AmountDiffers -30,000 minor units on 2610`, `W3 DocTypeWithoutToken + Proposal`, Identity I2 on `1410`: `-83,800,000 = -125,000,000 + 41,200,000`) plus per-state synthetic fixtures covering all 10 `MatchState`s and 3 negative controls in `src/erp_match.rs` (`bd-l7mc.2`).

## 10. Known gaps
- Live pinned `franken_accounting` (`git:41363acb`) execution of `mirror::tests::test_e2e_fa_sap_mirror_three_periods` and `mirror::tests::test_fa_acc_14_assert_balance_exact_and_pm1` via `scripts/e2e/fa_sap_mirror.sh` runs in `BD-213`'s FA conformance job (remains `#[ignore]` in default CI pending pinned FA binaries on CI/RCH workers); LabRuntime version of the 1,000-seed interleaving property test remains open until asupersync LabRuntime integration lands.
- The default command entry points use the plan's 120-second debug allowance. Deployment must
  bind the FA executable, book and issued token. Pinned live FA and daemon conformance and enterprise
  deployment remain open (`BD-215`). Signed intent outbox remains open (`BD-216`).
- Book-level genesis and mode binding, operator key provisioning, replay scheduling, and
  pinned native crash conformance remain open (`BD-216`). The staged record and explicit
  replay operation are scoped to one FA-mode Original and a selected approval.
- Verification of which SAP extract fields and lengths survive in pilot extracts (`OPEN` until pilot extracts exist).
- `fuzz/fuzz_targets/fmt_post_1.rs` exercises `decode_fmt_post_1`, `verify_folded_batch`, canonical `encode_fmt_post_1`, and `to_fa_subledger_json` (10 s release+debug-assertions smoke run: `110,960` executions, `cov 270`, `ft 373`, `36 MiB` peak RSS, `0` findings); 24 h `PO-PORT-1` soak remains open under `bd-197`.
- Dedicated 1xx refusal number for rule `I3` (`OPEN`, `BD-328`; currently emits active 1xx `FMINE-REF-101`, exit `3`).

## 11. Public API
- `outbox::{stage_original, load_original, stage_reviewed_plan, load_reviewed_plan, replay_reviewed_plan,
  replay_reviewed_batch, ReviewedReplay, ReplayBatchFailure, OutboxError, ReplayOutcome}`
- Re-exports from `fmine-registry`: `BookRow`, `BooksRegistry`, `LedgerOfRecord`.
- `automaton::{AutomatonMode, ModeScope, StateKind, StateSpec, TransitionSpec, AutomatonLoadError, PostingAutomaton, ObligationCounts, ObligationLedger, TransitionLogEntry, SlotRuntime, A1Report, POSTING_AUTOMATON_REL_PATH, AUTOMATON_SCHEMA_VERSION, check_a1}`.
- `trunk_guard::{TrunkChannel, TrunkPostIntent, FaCommand, FA_MAX_IDEMPOTENCY_KEY_BYTES, plan_trunk_post}`.
- `client::{prepare_external_workpaper, PreparedExternalWorkpaper, ExternalPostIntent, EXTERNAL_WORKPAPER_MIME, FaDaemon, FaClientError, dry_run, DryRunPlan, DryRunError, EntryReadback, MatchingEntry, CommitReceipt}`.
- `client::{replay_certified_activity, ActivityExpectation, CertifiedActivity, ActivityRow}`.
- `cost_activity::{evaluate_certified_activity, AccountCostMap, AccountCostTreatment, AccountCostDecision, CertifiedCostReceipt}`.
- `merkle_fold::{fold_slot, verify_folded_batch, encode_fmt_post_1, decode_fmt_post_1, fa_external_detail_wire_bytes, build_idempotency_key, format_minor_amount, FoldSlotRequest, FoldSlotResult, FoldedBatch, DetailRow, SummaryLeg, LeafInclusionProof, SourceMovement, SourceLine, LegKey, DimensionTag, PostingSide, FoldGranularity}` (`BD-217`, `FMT-POST-1`).
- `mirror::{FA_MAX_ORDINARY_ENTRY_LEGS, FA_MAX_EVIDENCE_REFS, FA_MONEY_CURRENCY_SCALES, MIRROR_KEY_PREFIX, MIRROR_SLOT_KIND, GoLiveCsvColumnMap, GoLiveMigrationSpec, GoLiveMigrationPlan, MirrorDocument, MirrorEntryClass, MirrorEntryLeg, MirrorSplitConfig, MirrorEntryPlan, MirrorPeriodPlan, MirrorPeriodRequest, FaPeriodState, MirrorPeriodStatus, AppliedMirrorState, ReextractAction, BalanceAttestationRecord, FaRef140Error, PeriodCertification, InProcessErpBook, MirrorStepLog, MirrorSummaryLog, AssertBalanceRequest, AssertBalanceOutcome, DimensionTbRequest, DimensionTbOutcome, MirrorPostOutcome, mirror_currency_scale, format_signed_minor_amount, parse_signed_minor_amount, build_mirror_idempotency_key, build_mirror_adjusting_key, build_mirror_reversal_key, plan_golive_period_balances_import, ingest_raw_extract, group_and_validate_erp_documents, compute_extract_digest, compute_erp_trial_balance, plan_mirror_period, plan_mirror_reextract, build_assert_balance_args, run_fa_assert_balance, parse_assert_balance_reply, build_dimension_tb_args, run_fa_dimension_tb, parse_dimension_tb_reply, run_fa_mirror_post}` (`bd-l7mc.3`).
- `token::{Token, TokenBinding, TokenRegistry, SiteExtractProfile, ORIGIN_TOKEN_DOMAIN, ORIGIN_TOKEN_LEN, derive_token, issue_token}`.
- `erp_match::{PostingLeg, ReviewedWorkpaper, RawSapExtractRow, SapLine, ManualMatchAttestation, MatchState, ReversalLink, Proposal, MatchItem, AccountI2, MatchReport, match_period, match_period_with_attestations}`.

## 12. Proof obligations
- `BD-214` / `§26.9 A1` / `PO-BED-4` / `PO-BED-5` / `PO-BED-9`: `automaton::tests::test_workspace_posting_automaton_passes_all_a1_checks`, `automaton::tests::test_erp_mode_refuses_fa_trunk_transitions_and_reaches_matched_or_exception`, `automaton::tests::test_1000_seeded_philox_traces_replay_deterministically_and_conserve_obligations`, `automaton::tests::test_a1_catches_unreachable_dead_uncancellable_leaky_and_erp_escape_mutations`.
- `ADR-ERP-MIRROR-01` / `I3` (`bd-l7mc.1`): `trunk_guard::tests::test_erp_book_refuses_bridge_trunk_post_before_any_fa_command`, `trunk_guard::tests::test_fa_book_bridge_post_planned`, `trunk_guard::tests::test_erp_book_mirror_post_planned`, `trunk_guard::tests::test_fa_book_refuses_erp_mirror_channel`, `trunk_guard::tests::test_mismatched_book_id_and_overlong_key_refused`.
- `ADR-ERP-MIRROR-01` / `I2` (`bd-l7mc.2`): `token::tests::test_token_deterministic`, `token::tests::test_token_g0_g1_differ`, `token::tests::test_token_collision_refused_at_issue`, `token::tests::test_token_depends_on_workpaper_digest`, `erp_match::tests::test_worked_example_2027_p03_known_answers`, `erp_match::tests::test_state_matched`, `erp_match::tests::test_state_amount_differs`, `erp_match::tests::test_state_partial`, `erp_match::tests::test_state_duplicate`, `erp_match::tests::test_state_reversed`, `erp_match::tests::test_state_unposted`, `erp_match::tests::test_state_foreign_token`, `erp_match::tests::test_state_doctype_without_token`, `erp_match::tests::test_state_token_without_doctype`, `erp_match::tests::test_proposal_requires_person_confirmation`, `erp_match::tests::test_stripped_token_never_double_counts`, `erp_match::tests::test_token_on_two_documents_flagged`, `erp_match::tests::test_edited_amount_is_amount_differs`.
- `ADR-ERP-MIRROR-01` / `I1` / `FA-ACC-14` (`bd-l7mc.3`): `mirror::tests::test_mirror_key_le_64_bytes`, `mirror::tests::test_mirror_split_by_whole_documents_never_by_account`, `mirror::tests::test_reextract_open_period_reverses_and_replaces_g_plus_1`, `mirror::tests::test_reextract_closed_period_posts_adjusting`, `mirror::tests::test_worked_example_rejected_rule_double_counts_412000`, `mirror::tests::test_mirror_drop_tokened_lines_mutation_is_caught`, `mirror::tests::test_interleavings_preserve_i1_i3_1000_seeds`, `mirror::tests::test_golive_period_balances_plan_and_money_only_guard`, `mirror::tests::test_subprocess_assert_balance_dimension_tb_and_exit9_no_blind_retry`, plus `#[ignore]` live FA conformance tests `mirror::tests::test_e2e_fa_sap_mirror_three_periods` and `mirror::tests::test_fa_acc_14_assert_balance_exact_and_pm1` (`scripts/e2e/fa_sap_mirror.sh`).
- `BD-217` / `PO-BULL-3` / `FA-ACC-04` (`FMT-POST-1` Merkle folding): `merkle_fold::tests::test_exact_fa_wire_bytes_matches_int_fa_001_empirical_measurement`, `merkle_fold::tests::test_fa_acc_04_accepts_bounded_refuses_129_rows_oversize_wire_and_non_folding_summary`, `merkle_fold::tests::test_overflow_splits_by_cost_center_then_product_then_balanced_chunks_and_conserves_totals`, `merkle_fold::tests::test_po_bull_3_200_seeded_philox_months_preserve_bounds_mmr_proofs_and_conservation`, `merkle_fold::tests::test_idempotency_key_grammar_and_64_byte_cap`, `merkle_fold::tests::test_fa_subledger_json_emits_entity_party_and_refuses_unsupported_dimensions`.
