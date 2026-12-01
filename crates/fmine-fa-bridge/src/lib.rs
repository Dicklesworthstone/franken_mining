//! FrankenMining Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`, `BD-214`).
//!
//! Determinism: Exact

pub mod automaton;
pub mod client;
pub mod cost_activity;
pub mod erp_match;
pub mod merkle_fold;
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
pub use token::{
    ORIGIN_TOKEN_DOMAIN, ORIGIN_TOKEN_LEN, SiteExtractProfile, Token, TokenBinding, TokenRegistry,
    derive_token, issue_token,
};
pub use trunk_guard::{
    FA_MAX_IDEMPOTENCY_KEY_BYTES, FaCommand, TrunkChannel, TrunkPostIntent, plan_trunk_post,
};
