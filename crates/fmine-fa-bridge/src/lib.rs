//! FrankenMining Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`).
//!
//! Determinism: Exact

pub mod erp_match;
pub mod token;
pub mod trunk_guard;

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
