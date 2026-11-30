//! FrankenMining Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`, `BD-214`).
//!
//! Determinism: Exact

pub mod automaton;
pub mod client;
pub mod erp_match;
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
pub use token::{
    ORIGIN_TOKEN_DOMAIN, ORIGIN_TOKEN_LEN, SiteExtractProfile, Token, TokenBinding, TokenRegistry,
    derive_token, issue_token,
};
pub use trunk_guard::{
    FA_MAX_IDEMPOTENCY_KEY_BYTES, FaCommand, TrunkChannel, TrunkPostIntent, plan_trunk_post,
};
