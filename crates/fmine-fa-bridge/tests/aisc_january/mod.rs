//! DESIGN (bd-ucir). Synthetic USD inputs shared by the offline example and close test.
//! Determinism: Exact

#![allow(clippy::expect_used)]

use super::{
    BookRow, FoldGranularity, FoldSlotRequest, LedgerOfRecord, PostingSide, SourceLine,
    SourceMovement,
    client::ActivityExpectation,
    cost_activity::{AccountCostMap, AccountCostTreatment, audit::AiscReview},
};
use fmine_claim::{Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, anchor::SourceAnchor, sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
use fmine_metrics::{
    definitions::{
        bundled_registry,
        claims::{self, CostInput, CostValue, Scope},
    },
    guidance::{Ownership, Period},
};
use fmine_units::ExactQty;

pub fn assumptions(site: &str, year: u16, month: u8, ounces: i128) -> [Claim<CostInput>; 2] {
    scoped_assumptions(site, year, month, ounces, Ownership::Full)
}

pub fn scoped_assumptions(
    site: &str,
    year: u16,
    month: u8,
    ounces: i128,
    ownership: Ownership,
) -> [Claim<CostInput>; 2] {
    cost_assumptions(site, year, month, ounces, ownership, "aisc@wgc-2018")
}

pub fn cost_assumptions(
    site: &str,
    year: u16,
    month: u8,
    quantity: i128,
    ownership: Ownership,
    definition: &str,
) -> [Claim<CostInput>; 2] {
    let registry = bundled_registry().expect("bundled cost definitions");
    let input = |value| {
        let x = CostInput {
            scope: Scope {
                issuer: "synthetic".into(),
                subject: site.into(),
                ownership,
                period: Period {
                    year,
                    first_month: month,
                    last_month: month,
                },
                basis: "USD accrual".into(),
            },
            value,
        };
        let tag = x.canonical_tag();
        let add = x.additivity();
        let anchor = match x.value {
            CostValue::SoldOunces(_) => SourceAnchor::new(
                "sold.oz",
                sha256(quantity.to_string().as_bytes()).0,
                "whole gold ounces sold",
            ),
            CostValue::SoldPounds(_) => SourceAnchor::new(
                "sold.lb",
                sha256(quantity.to_string().as_bytes()).0,
                "whole copper pounds sold",
            ),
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
    let sold = ExactQty::from_integer(quantity);
    [
        input(CostValue::Rule {
            definition: definition.into(),
            definition_tag: claims::definition_tag(&registry, definition).expect("registered cost"),
            complete: true,
        }),
        input(if definition.contains(".copper@") {
            CostValue::SoldPounds(sold)
        } else {
            CostValue::SoldOunces(sold)
        }),
    ]
}

pub fn cost_map(book: [u8; 16], period: &str) -> AccountCostMap<'_> {
    use AccountCostTreatment::{Exclude, Map};
    let debit = |item| Map {
        item,
        positive_side: PostingSide::Debit,
    };
    AccountCostMap::new(
        book,
        period,
        [
            ("6100", debit("on_site_mining_costs")),
            ("6200", debit("on_site_general_and_administrative")),
            ("6300", debit("royalties_and_production_taxes")),
            ("6400", debit("third_party_smelting_refining_transport")),
            ("6500", debit("capital_expenditure_sustaining")),
            (
                "6600",
                debit("capitalised_stripping_and_underground_development_sustaining"),
            ),
            ("6700", debit("lease_payments")),
            (
                "4900",
                Map {
                    item: "by_product_credits",
                    positive_side: PostingSide::Credit,
                },
            ),
            ("7100", debit("capital_expenditure_non_sustaining")),
            ("7200", debit("exploration_and_study_non_sustaining")),
            ("2100", Exclude),
        ],
    )
    .expect("synthetic gold account map")
}

/// January's movement comes from the synthetic close. No value is read back
/// out of the FA plan to supply its own expected postings or sold gold.
pub fn review<T>(run: impl FnOnce(AiscReview<'_>) -> T) -> T {
    // FACT (aisc_jan_2027.json.capture.toml). Pin the saved FA rendering,
    // its native coordinates and the originating synthetic intent separately.
    fn hex<const N: usize>(s: &str) -> [u8; N] {
        assert_eq!(s.len(), 2 * N);
        std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex pin"))
    }
    let intent = Digest32(hex(
        "6b1548845a5b8935e027f8905349117af3bca65a8a836b8804c64f0cd22783dd",
    ));
    let reply = include_bytes!("../../../../fixtures/fmine-fa-bridge/aisc_jan_2027.json");
    let book = BookRow {
        book_id: "AU01".into(),
        site: "GOLD1".into(),
        legal_entity: "SYN".into(),
        ledger_of_record: LedgerOfRecord::Fa,
    };
    let slot = FoldSlotRequest {
        book_id: book.book_id.clone(),
        slot_kind: "extsub".into(),
        site_id: book.site.clone(),
        family_or_step: "cost".into(),
        period: "2027-01".into(),
        generation: 0,
        effective_date: "2027-01-31".into(),
        feed: "synthetic".into(),
        unit_decimals: [("USD".into(), 2)].into(),
        granularity: FoldGranularity::PerMovementSlice,
    };
    let lines = [
        ("6100", 850_000_000_i128),
        ("6200", 120_000_000),
        ("6300", 65_000_000),
        ("6400", 45_000_000),
        ("6500", 210_000_000),
        ("6600", 95_000_000),
        ("6700", 25_000_000),
        ("4900", -85_000_000),
        ("7100", 150_000_000),
        ("7200", 40_000_000),
        ("2100", -1_515_000_000),
    ]
    .into_iter()
    .zip(0_u32..)
    .map(|((account, cents), line_seq)| SourceLine {
        ledger_batch_digest: intent,
        line_seq,
        account: account.into(),
        side: if cents > 0 {
            PostingSide::Debit
        } else {
            PostingSide::Credit
        },
        unit: "USD".into(),
        amount_minor: cents.abs(),
        dimensions: vec![],
    })
    .collect();
    let movements = [SourceMovement {
        movement_id: "jan-close".into(),
        cost_center: "mine".into(),
        product: "Au".into(),
        lines,
    }];
    let expected = ActivityExpectation {
        native_book: hex("4292e03ee9d0c81dfb5fa721d7740115"),
        period: "FY2027-P01",
        known_at: 6,
        certificate: Digest32(hex(
            "f7f424199517a31dc873bcd55cd47296eed865fbd12564a089165dd2e169943c",
        )),
    };
    let map = cost_map(expected.native_book, expected.period);
    let claims = assumptions(&book.site, 2027, 1, 10_000);
    run(AiscReview {
        book: &book,
        slot: &slot,
        movements: &movements,
        expected,
        reply,
        reply_sha256: Digest32(hex(
            "7cfbe17f457d19a11000640769bfe6c667632aa2f98c3b8c1da6ffd984e6e4ff",
        )),
        map: &map,
        approved_map_sha256: sha256(&map.binding_bytes(&claims[0].value)),
        claims: &claims,
        classification: &Confidentiality::internal(),
    })
}
