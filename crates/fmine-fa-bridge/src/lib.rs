//! FrankenMining Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`, `BD-214`).
//!
//! Determinism: Exact

#[cfg(feature = "synthetic-aisc")]
#[path = "../tests/aisc_january/mod.rs"]
pub mod aisc_january;
pub mod automaton;
pub mod client;
pub mod cost_activity;
pub mod erp_match;
pub mod merkle_fold;
pub mod mirror;
pub mod outbox;
pub mod token;
pub mod trunk_guard;

pub use automaton::{
    A1Report, AUTOMATON_SCHEMA_VERSION, AutomatonLoadError, AutomatonMode, ModeScope,
    ObligationCounts, ObligationLedger, POSTING_AUTOMATON_REL_PATH, PostingAutomaton, SlotRuntime,
    StateKind, StateSpec, TransitionLogEntry, TransitionSpec, check_a1,
};
pub use erp_match::{
    AccountI2, ManualMatchAttestation, MatchItem, MatchReport, MatchState, PostingLeg, Proposal,
    RawSapExtractRow, ReversalLink, ReviewedWorkpaper, SapLine, match_period,
    match_period_with_attestations,
};
pub use fmine_registry::books::{BookRow, BooksRegistry, LedgerOfRecord};
pub use merkle_fold::{
    DetailRow, DimensionTag, FA_EXTERNAL_SUBLEDGER_FORMAT, FA_MAX_BATCH_KEY_BYTES,
    FA_MAX_FEED_BYTES, FMT_POST_1_TAG, FMT_POST_1_VERSION, FoldGranularity, FoldSlotRequest,
    FoldSlotResult, FoldedBatch, LeafInclusionProof, LegKey, MAX_DETAIL_BYTES, MAX_DETAIL_ROWS,
    MAX_DIMENSIONS_PER_LEG, MAX_SUMMARY_LEGS, PostingSide, SourceLine, SourceMovement, SummaryLeg,
    build_idempotency_key, decode_fmt_post_1, encode_fmt_post_1, fa_external_detail_wire_bytes,
    fold_slot, format_minor_amount, verify_folded_batch,
};
pub use mirror::{
    AppliedMirrorState, AssertBalanceOutcome, AssertBalanceRequest, BalanceAttestationRecord,
    DimensionTbOutcome, DimensionTbRequest, FA_MAX_EVIDENCE_REFS, FA_MAX_ORDINARY_ENTRY_LEGS,
    FA_MONEY_CURRENCY_SCALES, FaPeriodState, FaRef140Error, GoLiveCsvColumnMap,
    GoLiveMigrationPlan, GoLiveMigrationSpec, InProcessErpBook, MIRROR_KEY_PREFIX,
    MIRROR_SLOT_KIND, MirrorDocument, MirrorEntryClass, MirrorEntryLeg, MirrorEntryPlan,
    MirrorPeriodPlan, MirrorPeriodRequest, MirrorPeriodStatus, MirrorPostOutcome,
    MirrorSplitConfig, MirrorStepLog, MirrorSummaryLog, PeriodCertification, ReextractAction,
    build_assert_balance_args, build_dimension_tb_args, build_mirror_adjusting_key,
    build_mirror_idempotency_key, build_mirror_reversal_key, compute_erp_trial_balance,
    compute_extract_digest, format_signed_minor_amount, group_and_validate_erp_documents,
    ingest_raw_extract, mirror_currency_scale, parse_assert_balance_reply,
    parse_dimension_tb_reply, parse_signed_minor_amount, plan_golive_period_balances_import,
    plan_mirror_period, plan_mirror_reextract, run_fa_assert_balance, run_fa_dimension_tb,
    run_fa_mirror_post,
};
pub use token::{
    ORIGIN_TOKEN_DOMAIN, ORIGIN_TOKEN_LEN, SiteExtractProfile, Token, TokenBinding, TokenRegistry,
    derive_token, issue_token,
};
pub use trunk_guard::{
    FA_MAX_IDEMPOTENCY_KEY_BYTES, FaCommand, TrunkChannel, TrunkPostIntent, plan_trunk_post,
};
