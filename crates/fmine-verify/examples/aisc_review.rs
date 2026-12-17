//! Synthetic March trial balance (invented) or pinned January FA draft for offline replay.
//! Determinism: Exact

pub use fmine_fa_bridge::aisc_january as january;

use fmine_claim::Confidentiality;
use fmine_core::{Digest32, sha256};
use fmine_fa_bridge::{
    BookRow, FoldGranularity, FoldSlotRequest, LedgerOfRecord, PostingSide, SourceLine,
    SourceMovement,
    client::ActivityExpectation,
    cost_activity::{AccountCostMap, AccountCostTreatment, audit::AiscReview},
};
use fmine_metrics::guidance::Ownership;
#[cfg(not(test))]
use fmine_units::ExactQty;

#[cfg(not(test))]
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let pin = match args.as_slice() {
        [directory, revision] => review_with(
            "BOOK",
            |_| {},
            |review| review.export_to(revision, std::path::Path::new(directory)),
        ),
        [directory, revision, flag] if flag == "--draft" => january::review(|review| {
            review.export_calendar_draft_to(revision, std::path::Path::new(directory))
        }),
        [directory, revision, flag, site, rest @ ..] if flag == "--site" => {
            let definition = match rest {
                [] => "aisc@wgc-2018",
                [opt, id] if opt == "--definition" => id.as_str(),
                _ => return Err("expected --definition ID after site".into()),
            };
            let copper = match definition {
                "aisc@wgc-2018" | "aic@wgc-2018" | "tcc.gold@barrick-q2-2026" | "aisc.gold@barrick-q2-2026" => false,
                "c1.copper@barrick-q2-2026" | "aisc.copper@barrick-q2-2026" => true,
                _ => return Err("unsupported cost definition".into()),
            };
            let (book, name, native, ounces, share) = match site.as_str() {
                "west" => ("WEST", "West", 3, 100, (1, 2)),
                "west-restated" => ("WEST", "West", 3, 100, (3, 5)),
                "east" => ("EAST", "East", 4, 200, (9, 20)),
                _ => return Err("expected west, west-restated or east".into()),
            };
            let share = ExactQty::new(share.0, share.1).map_err(|_| "invalid example share")?;
            let (native, quantity) = if copper {
                (native + 2, ounces * 4)
            } else if definition.contains(".gold@") {
                (native + 4, ounces)
            } else {
                (native, ounces)
            };
            march((book, name, native), quantity, Ownership::Attributable { share }, definition,
                |_| {}, |review| review.export_cost_to(revision, definition, std::path::Path::new(directory)))
        }
        _ => return Err("expected a new directory and a code revision [--draft | --site west|west-restated|east [--definition ID]]".into()),
    }
    .map_err(|e| e.what)?;
    println!("{pin}");
    Ok(())
}

// Fixed synthetic data shared with the binary tamper tests.
pub fn review_with<T>(
    book_id: &str,
    change: impl FnOnce(&mut [SourceMovement]),
    run: impl FnOnce(AiscReview<'_>) -> T,
) -> T {
    scoped_review(book_id, "SITE", 1, 100, Ownership::Full, change, run)
}

pub fn scoped_review<T>(
    book_id: &str,
    site: &str,
    native: u8,
    ounces: i128,
    ownership: Ownership,
    change: impl FnOnce(&mut [SourceMovement]),
    run: impl FnOnce(AiscReview<'_>) -> T,
) -> T {
    march(
        (book_id, site, native),
        ounces,
        ownership,
        "aisc@wgc-2018",
        change,
        run,
    )
}

#[allow(clippy::expect_used)]
pub fn march<T>(
    (book_id, site, native): (&str, &str, u8),
    quantity: i128,
    ownership: Ownership,
    definition: &str,
    change: impl FnOnce(&mut [SourceMovement]),
    run: impl FnOnce(AiscReview<'_>) -> T,
) -> T {
    let claims = january::cost_assumptions(site, 2026, 3, quantity, ownership, definition);
    let copper = definition.contains(".copper@");
    let reconciliation = copper || definition.contains(".gold@");
    let book = BookRow {
        book_id: book_id.into(),
        site: site.into(),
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
    let batch = if native == 1 {
        sha256(b"synthetic March")
    } else {
        sha256(format!("synthetic March book {native}").as_bytes())
    };
    let mut movements: Vec<_> = (0..65)
        .map(|i| {
            let line = |account: &str, side, seq| SourceLine {
                ledger_batch_digest: batch,
                line_seq: seq,
                account: account.into(),
                side,
                unit: "USD".into(),
                amount_minor: if i == 0 { 86_001 } else { 1_000 },
                dimensions: vec![],
            };
            let account = match (reconciliation, i) {
                (true, 1..=10) => "6200",
                (true, 11..=15) => "6300",
                _ => "6100",
            };
            SourceMovement {
                movement_id: format!("m{i:02}"),
                cost_center: "mine".into(),
                product: if copper { "Cu" } else { "Au" }.into(),
                lines: vec![
                    line(account, PostingSide::Debit, 0),
                    line("2100", PostingSide::Credit, 1),
                ],
            }
        })
        .collect();
    change(&mut movements);
    let expected = ActivityExpectation {
        native_book: [native; 16],
        period: "2026-03",
        known_at: 7,
        certificate: if native == 1 {
            Digest32([2; 32])
        } else {
            sha256(&[native])
        },
    };
    let debit = |item| AccountCostTreatment::Map {
        item,
        positive_side: PostingSide::Debit,
    };
    let mut rules = vec![("2100", AccountCostTreatment::Exclude)];
    let expenses = if reconciliation {
        rules.extend([
            ("6100", debit("cost_of_sales")),
            ("6200", debit("depreciation_amortization_removed")),
            ("6300", debit("sustaining_leases")),
        ]);
        r#"{"code":"6100","type":"Expense","debits":"1350.01 USD","credits":"0.00 USD","net":"1350.01 USD"},{"code":"6200","type":"Expense","debits":"100.00 USD","credits":"0.00 USD","net":"100.00 USD"},{"code":"6300","type":"Expense","debits":"50.00 USD","credits":"0.00 USD","net":"50.00 USD"}"#
    } else {
        rules.push(("6100", debit("on_site_mining_costs")));
        r#"{"code":"6100","type":"Expense","debits":"1500.01 USD","credits":"0.00 USD","net":"1500.01 USD"}"#
    };
    let map = AccountCostMap::new(expected.native_book, expected.period, rules)
        .expect("synthetic account map");
    let map_hash = sha256(&map.binding_bytes(&claims[0].value));
    let reply = format!(
        r#"{{"v":1,"event":"trial_balance","book":"{}","certificate":"{}","coordinate":{{"branch":"trunk","known_at":7,"effective":"period:2026-03"}},"data":{{"periods":["2026-03"],"known_at":7,"effective_through":null,"activity":true,"mode":"activity","balanced":true,"dimension":null,"rows":[{expenses},{{"code":"2100","type":"Liability","debits":"0.00 USD","credits":"1500.01 USD","net":"-1500.01 USD"}}],"unit_totals":[{{"unit":"USD","debits":"1500.01 USD","credits":"1500.01 USD"}}]}}}}"#,
        format!("{native:02x}").repeat(16),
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
