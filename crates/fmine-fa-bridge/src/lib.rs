//! FrankenMining Bullion accounting bridge (`§21.3`, `ADR-ERP-MIRROR-01`, `bd-l7mc`).
//!
//! Determinism: Exact

pub mod trunk_guard;

pub use fmine_registry::books::{BookRow, BooksRegistry, LedgerOfRecord};
pub use trunk_guard::{
    FA_MAX_IDEMPOTENCY_KEY_BYTES, FaCommand, TrunkChannel, TrunkPostIntent, plan_trunk_post,
};
