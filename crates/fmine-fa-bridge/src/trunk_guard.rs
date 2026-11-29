//! Single-channel trunk posting guard for FA vs ERP-mode books
//! (`ADR-ERP-MIRROR-01`, `bd-l7mc.1`, rule `I3`).
//!
//! For any book whose `ledger_of_record` is `erp:<system>`, the ERP stays the statutory ledger
//! and the ERP mirror is the sole trunk channel into FA. Bridge-originated FM trunk posts are
//! refused with a registered `1xx` refusal (exit `3`) before any [`FaCommand`] is constructed.
//!
//! Determinism: Exact

use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::books::{BookRow, LedgerOfRecord};

/// Maximum idempotency key length enforced by `franken_accounting` (`registries/limits.toml:34-35`).
pub const FA_MAX_IDEMPOTENCY_KEY_BYTES: usize = 64;

/// Channel attempting to post money into an FA book's trunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrunkChannel {
    /// Direct bridge posting of FrankenMining-originated summary or close entries.
    /// Permitted only on `ledger_of_record = "fa"` books.
    BridgePost,
    /// Balanced ERP trial-balance mirror entry rebuilt from ERP extracts.
    /// Permitted only on `ledger_of_record = "erp:<system>"` books.
    ErpMirror,
}

/// Canonical posting intent submitted to [`plan_trunk_post`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrunkPostIntent {
    /// Target `book_id`; must equal the validated [`BookRow::book_id`].
    pub book_id: String,
    /// Accounting period identifier (for example `"2027-P03"`).
    pub period: String,
    /// Deterministic idempotency key (1..=64 non-whitespace ASCII bytes).
    pub idempotency_key: String,
    /// Path to the canonical intent payload passed to `fa --json post --intent`.
    pub intent_path: String,
    /// 32-byte digest of the supporting Workpaper or mirror evidence bundle.
    pub workpaper_digest: [u8; 32],
}

/// Planned `fa --json` subprocess command (pure argv specification; no process is spawned here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaCommand {
    /// Executable name (`"fa"`).
    pub program: &'static str,
    /// Deterministic command-line arguments.
    pub args: Vec<String>,
    /// Book targeted by this command.
    pub book_id: String,
    /// Verified trunk channel that authorized this command.
    pub channel: TrunkChannel,
    /// Verified idempotency key bound to this command.
    pub idempotency_key: String,
}

/// Plans a trunk posting command after enforcing `ADR-ERP-MIRROR-01` rule `I3`.
///
/// For `LedgerOfRecord::Erp(_)` books, `TrunkChannel::BridgePost` is refused with a registered
/// `1xx` refusal (exit `3`) before any [`FaCommand`] exists.
pub fn plan_trunk_post(
    book: &BookRow,
    channel: TrunkChannel,
    intent: &TrunkPostIntent,
) -> Result<FaCommand, Refusal> {
    if intent.book_id != book.book_id {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "intent book_id '{}' does not match validated book row '{}'",
                intent.book_id, book.book_id
            ),
        ));
    }

    validate_intent_fields(intent)?;

    match (&book.ledger_of_record, channel) {
        (LedgerOfRecord::Erp(system), TrunkChannel::BridgePost) => {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "rule I3: bridge trunk post refused for ERP-mode book '{}' \
                     (ledger_of_record='erp:{system}'); the ERP mirror is the sole trunk channel \
                     (ADR-ERP-MIRROR-01; key='{}')",
                    book.book_id, intent.idempotency_key
                ),
            ));
        }
        (LedgerOfRecord::Fa, TrunkChannel::ErpMirror) => {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "ERP mirror post refused for FA-mode book '{}' (ledger_of_record='fa'); \
                     use TrunkChannel::BridgePost on FA books (ADR-ERP-MIRROR-01; key='{}')",
                    book.book_id, intent.idempotency_key
                ),
            ));
        }
        (LedgerOfRecord::Fa, TrunkChannel::BridgePost)
        | (LedgerOfRecord::Erp(_), TrunkChannel::ErpMirror) => {}
    }

    let channel_label = match channel {
        TrunkChannel::BridgePost => "bridge-post",
        TrunkChannel::ErpMirror => "erp-mirror",
    };

    let args = vec![
        "--json".to_string(),
        "post".to_string(),
        "--book".to_string(),
        book.book_id.clone(),
        "--period".to_string(),
        intent.period.clone(),
        "--intent".to_string(),
        intent.intent_path.clone(),
        "--idempotency-key".to_string(),
        intent.idempotency_key.clone(),
        "--channel".to_string(),
        channel_label.to_string(),
        "--dry-run".to_string(),
    ];

    Ok(FaCommand {
        program: "fa",
        args,
        book_id: book.book_id.clone(),
        channel,
        idempotency_key: intent.idempotency_key.clone(),
    })
}

fn validate_intent_fields(intent: &TrunkPostIntent) -> Result<(), Refusal> {
    if intent.period.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "trunk post intent period must not be empty",
        ));
    }
    if intent.intent_path.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "trunk post intent_path must not be empty",
        ));
    }
    if intent.idempotency_key.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "trunk post idempotency_key must not be empty",
        ));
    }
    if intent.idempotency_key.len() > FA_MAX_IDEMPOTENCY_KEY_BYTES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "trunk post idempotency_key length {} exceeds FA limit {} bytes",
                intent.idempotency_key.len(),
                FA_MAX_IDEMPOTENCY_KEY_BYTES
            ),
        ));
    }
    if !intent.idempotency_key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "trunk post idempotency_key must contain only non-whitespace printable ASCII",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn synthetic_erp_book() -> BookRow {
        BookRow {
            book_id: "BK-SYN-USD-IFRS".to_string(),
            site: "SYN".to_string(),
            legal_entity: "SYN1".to_string(),
            ledger_of_record: LedgerOfRecord::Erp("sap".to_string()),
        }
    }

    fn synthetic_fa_book() -> BookRow {
        BookRow {
            book_id: "BK-SYN-FA-USD-IFRS".to_string(),
            site: "SYN-FA".to_string(),
            legal_entity: "SYN2".to_string(),
            ledger_of_record: LedgerOfRecord::Fa,
        }
    }

    fn synthetic_intent(book_id: &str, key: &str) -> TrunkPostIntent {
        TrunkPostIntent {
            book_id: book_id.to_string(),
            period: "2027-P03".to_string(),
            idempotency_key: key.to_string(),
            intent_path: "outbox/synthetic_2027_p03.json".to_string(),
            workpaper_digest: [0xA5; 32],
        }
    }

    fn assert_registered_1xx_exit_3(refusal: &Refusal) {
        let spec = fmine_evidence::CATALOG
            .iter()
            .find(|s| s.code == refusal.code)
            .expect("refusal code must be registered in fmine_evidence::CATALOG");
        let num: u16 = spec
            .code
            .rsplit('-')
            .next()
            .expect("dash-separated refusal code")
            .parse()
            .expect("3-digit refusal code");
        assert!(
            (100..200).contains(&num),
            "expected 1xx domain-law refusal family, got {}",
            spec.code
        );
        assert_eq!(refusal.exit_code, 3, "1xx refusals must use exit code 3");
    }

    #[test]
    fn test_erp_book_refuses_bridge_trunk_post_before_any_fa_command() {
        let book = synthetic_erp_book();
        let intent = synthetic_intent(
            &book.book_id,
            "fmine1:BK-SYN-USD-IFRS:nrv:SYN:ore:2027-P03:g0",
        );
        let refusal = plan_trunk_post(&book, TrunkChannel::BridgePost, &intent)
            .expect_err("rule I3 must refuse BridgePost on an erp:sap book before any FaCommand");
        assert_registered_1xx_exit_3(&refusal);
        assert!(
            refusal.what.contains("rule I3") && refusal.what.contains("erp:sap"),
            "refusal detail must name rule I3 and ledger_of_record: {}",
            refusal.what
        );
    }

    #[test]
    fn test_fa_book_bridge_post_planned() {
        let book = synthetic_fa_book();
        let key = "fmine1:BK-SYN-FA-USD-IFRS:nrv:SYN-FA:ore:2027-P03:g0";
        let intent = synthetic_intent(&book.book_id, key);
        let cmd = plan_trunk_post(&book, TrunkChannel::BridgePost, &intent)
            .expect("FA book must plan BridgePost");
        assert_eq!(cmd.program, "fa");
        assert_eq!(cmd.book_id, book.book_id);
        assert_eq!(cmd.channel, TrunkChannel::BridgePost);
        assert_eq!(cmd.idempotency_key, key);
        assert!(
            cmd.args
                .starts_with(&["--json".to_string(), "post".to_string()])
        );
        assert!(cmd.args.contains(&"--dry-run".to_string()));
    }

    #[test]
    fn test_erp_book_mirror_post_planned() {
        let book = synthetic_erp_book();
        let key = "fmine1:BK-SYN-USD-IFRS:mirror:SYN1:2027-P03:g0";
        let intent = synthetic_intent(&book.book_id, key);
        let cmd = plan_trunk_post(&book, TrunkChannel::ErpMirror, &intent)
            .expect("ERP book must plan ErpMirror");
        assert_eq!(cmd.program, "fa");
        assert_eq!(cmd.book_id, book.book_id);
        assert_eq!(cmd.channel, TrunkChannel::ErpMirror);
        assert_eq!(cmd.idempotency_key, key);
        assert!(cmd.args.contains(&"erp-mirror".to_string()));
    }

    #[test]
    fn test_fa_book_refuses_erp_mirror_channel() {
        let book = synthetic_fa_book();
        let intent = synthetic_intent(
            &book.book_id,
            "fmine1:BK-SYN-FA-USD-IFRS:mirror:SYN2:2027-P03:g0",
        );
        let refusal = plan_trunk_post(&book, TrunkChannel::ErpMirror, &intent)
            .expect_err("FA-mode book must refuse ErpMirror channel");
        assert_registered_1xx_exit_3(&refusal);
    }

    #[test]
    fn test_mismatched_book_id_and_overlong_key_refused() {
        let book = synthetic_fa_book();
        let wrong_book = synthetic_intent("BK-OTHER", "fmine1:key:g0");
        let err = plan_trunk_post(&book, TrunkChannel::BridgePost, &wrong_book)
            .expect_err("book_id mismatch must be refused");
        assert_eq!(err.code, "FMINE-REF-105");
        assert_registered_1xx_exit_3(&err);

        let long_key = "k".repeat(FA_MAX_IDEMPOTENCY_KEY_BYTES + 1);
        let overlong = synthetic_intent(&book.book_id, &long_key);
        let err = plan_trunk_post(&book, TrunkChannel::BridgePost, &overlong)
            .expect_err("key > 64 bytes must be refused");
        assert_registered_1xx_exit_3(&err);
    }
}
