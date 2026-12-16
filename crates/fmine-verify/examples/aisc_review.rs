//! Synthetic March close for offline replay. The trial balance is invented.
//! Determinism: Exact

use fmine_claim::{Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, anchor::SourceAnchor, sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
use fmine_fa_bridge::{
    BookRow, FoldGranularity, FoldSlotRequest, LedgerOfRecord, PostingSide, SourceLine,
    SourceMovement,
    client::ActivityExpectation,
    cost_activity::{AccountCostMap, AccountCostTreatment, audit::AiscReview},
};
use fmine_metrics::{
    definitions::{
        bundled_registry,
        claims::{self, CostInput, CostValue, Scope},
    },
    guidance::{Ownership, Period},
};
use fmine_units::ExactQty;

#[cfg(not(test))]
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [directory, revision] = args.as_slice() else {
        return Err("expected a new directory and a code revision".into());
    };
    let pin = review_with(
        "BOOK",
        |_| {},
        |review| review.export_to(revision, std::path::Path::new(directory)),
    )
    .map_err(|e| e.what)?;
    println!("{pin}");
    Ok(())
}

// Fixed synthetic data shared with the binary tamper tests.
#[allow(clippy::expect_used)]
pub fn review_with<T>(
    book_id: &str,
    change: impl FnOnce(&mut [SourceMovement]),
    run: impl FnOnce(AiscReview<'_>) -> T,
) -> T {
    let definition = "aisc@wgc-2018";
    let registry = bundled_registry().expect("bundled gold definitions");
    let input = |value| {
        let x = CostInput {
            scope: Scope {
                issuer: "synthetic".into(),
                subject: "SITE".into(),
                ownership: Ownership::Full,
                period: Period {
                    year: 2026,
                    first_month: 3,
                    last_month: 3,
                },
                basis: "USD accrual".into(),
            },
            value,
        };
        let tag = x.canonical_tag();
        let add = x.additivity();
        let anchor = match x.value {
            CostValue::SoldOunces(_) => {
                SourceAnchor::new("sold.oz", sha256(b"100").0, "whole gold ounces sold")
            }
            _ => SourceAnchor::new(
                "rule",
                sha256(definition.as_bytes()).0,
                "approved definition",
            ),
        };
        Claim::new(
            claims::INPUT_METRIC,
            x,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            add,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Known,
            Confidentiality::internal(),
            vec![],
            vec![],
            vec![anchor],
        )
    };
    let claims = [
        input(CostValue::Rule {
            definition: definition.into(),
            definition_tag: claims::definition_tag(&registry, definition).expect("gold AISC"),
            complete: true,
        }),
        input(CostValue::SoldOunces(ExactQty::from_integer(100))),
    ];
    let book = BookRow {
        book_id: book_id.into(),
        site: "SITE".into(),
        legal_entity: "SYN".into(),
        ledger_of_record: LedgerOfRecord::Fa,
    };
    let slot = FoldSlotRequest {
        book_id: book_id.into(),
        slot_kind: "extsub".into(),
        site_id: book.site.clone(),
        family_or_step: "cost".into(),
        period: "2026-03".into(),
        generation: 0,
        effective_date: "2026-03-31".into(),
        feed: "synthetic".into(),
        unit_decimals: [("USD".into(), 2)].into(),
        granularity: FoldGranularity::PerMovementSlice,
    };
    // 65 balanced movements force two parts. The liability offsets each
    // expense without adding a second cost to the numerator.
    let mut movements: Vec<_> = (0..65)
        .map(|i| {
            let line = |account: &str, side, seq| SourceLine {
                ledger_batch_digest: sha256(b"synthetic March"),
                line_seq: seq,
                account: account.into(),
                side,
                unit: "USD".into(),
                amount_minor: if i == 0 { 86_001 } else { 1_000 },
                dimensions: vec![],
            };
            SourceMovement {
                movement_id: format!("m{i:02}"),
                cost_center: "mine".into(),
                product: "Au".into(),
                lines: vec![
                    line("6100", PostingSide::Debit, 0),
                    line("2100", PostingSide::Credit, 1),
                ],
            }
        })
        .collect();
    change(&mut movements);
    let expected = ActivityExpectation {
        native_book: [1; 16],
        period: "2026-03",
        known_at: 7,
        certificate: Digest32([2; 32]),
    };
    let map = AccountCostMap::new(
        expected.native_book,
        expected.period,
        [
            (
                "6100",
                AccountCostTreatment::Map {
                    item: "on_site_mining_costs",
                    positive_side: PostingSide::Debit,
                },
            ),
            ("2100", AccountCostTreatment::Exclude),
        ],
    )
    .expect("synthetic account map");
    let map_hash = sha256(&map.binding_bytes(&claims[0].value));
    let reply = format!(
        r#"{{"v":1,"event":"trial_balance","book":"{}","certificate":"{}","coordinate":{{"branch":"trunk","known_at":7,"effective":"period:2026-03"}},"data":{{"periods":["2026-03"],"known_at":7,"effective_through":null,"activity":true,"mode":"activity","balanced":true,"dimension":null,"rows":[{{"code":"6100","type":"Expense","debits":"1500.01 USD","credits":"0.00 USD","net":"1500.01 USD"}},{{"code":"2100","type":"Liability","debits":"0.00 USD","credits":"1500.01 USD","net":"-1500.01 USD"}}],"unit_totals":[{{"unit":"USD","debits":"1500.01 USD","credits":"1500.01 USD"}}]}}}}"#,
        "01".repeat(16),
        expected.certificate
    );
    run(AiscReview {
        book: &book,
        slot: &slot,
        movements: &movements,
        expected,
        reply: reply.as_bytes(),
        reply_sha256: sha256(reply.as_bytes()),
        map: &map,
        approved_map_sha256: map_hash,
        claims: &claims,
        classification: &Confidentiality::internal(),
    })
}
