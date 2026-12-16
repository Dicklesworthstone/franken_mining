//! Synthetic 3-site × 3-month close (`GATE-POST-01`, `BD-218`) and synthetic FA-book WGC AISC
//! variant reproduction (`GATE-BULL-02` / `PO-BULL-4`, `BD-221`).
//!
//! Determinism: Exact
//!
//! Scope note (AGENTS honesty discipline): this integration test exercises the real production
//! `fmine-fa-bridge` and `fmine-metrics` code paths (automaton, Merkle folder, trunk guard,
//! ERP SAP-mirror planner/book/matcher, token-bound certified activity replay, digest-approved
//! account cost map, and WGC metric engine) on synthetic books and a synthetic `fa` replay shim.
//! It does not substitute for live pinned-FA daemon execution (`bd-213` / `INT-FA-001`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod aisc_january;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_claim::{Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
use fmine_fa_bridge::client::{ActivityExpectation, FaDaemon, replay_certified_activity};
use fmine_fa_bridge::cost_activity::evaluate_certified_activity;
use fmine_fa_bridge::{
    AutomatonMode, BookRow, FaPeriodState, FoldGranularity, FoldSlotRequest, InProcessErpBook,
    LedgerOfRecord, MAX_DETAIL_ROWS, MAX_SUMMARY_LEGS, MatchState, MirrorPeriodRequest,
    MirrorSplitConfig, PostingAutomaton, PostingLeg, PostingSide, RawSapExtractRow,
    ReextractAction, ReviewedWorkpaper, SiteExtractProfile, SourceLine, SourceMovement,
    TokenRegistry, TrunkChannel, TrunkPostIntent, check_a1, decode_fmt_post_1, encode_fmt_post_1,
    fold_slot, ingest_raw_extract, issue_token, match_period, plan_mirror_period,
    plan_mirror_reextract, plan_trunk_post, verify_folded_batch,
};
use fmine_fa_bridge::{client, cost_activity};
use fmine_metrics::definitions::bundled_registry;
use fmine_metrics::definitions::claims::{self, CostInput, CostValue, Scope};
use fmine_metrics::guidance::{Ownership, Period};
use fmine_runtime::budget::FaBuild;
use fmine_runtime::region::{Cx, FinanceBridgeRegion, NodeRegion};
use fmine_units::{Currency, ExactQty, Money};

static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

struct RemoveFileOnDrop(PathBuf);
impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn build_synthetic_movements(
    site: &str,
    month_idx: u32,
    count: usize,
    base_cents: i128,
) -> Vec<SourceMovement> {
    let cost_centers = ["PIT-N", "PIT-S", "MILL", "ADMIN"];
    let products = ["AU", "AG", "CU"];
    let expense_accounts = ["6100", "6200", "6300", "6500"];
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let amt = base_cents + ((i as i128 % 17) + 1) * 1_000 + i128::from(month_idx) * 250;
        let cc = cost_centers[i % cost_centers.len()];
        let prod = products[i % products.len()];
        let acct = expense_accounts[i % expense_accounts.len()];
        let mut digest_bytes = [0_u8; 32];
        digest_bytes[0] = (month_idx as u8).wrapping_add(1);
        digest_bytes[1] = (i & 0xFF) as u8;
        digest_bytes[2] = ((i >> 8) & 0xFF) as u8;
        digest_bytes[3] = site.as_bytes()[0];
        let batch_digest = Digest32(digest_bytes);
        out.push(SourceMovement {
            movement_id: format!("{site}-m{month_idx:02}-{i:04}"),
            cost_center: cc.into(),
            product: prod.into(),
            lines: vec![
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 0,
                    account: acct.into(),
                    side: PostingSide::Debit,
                    unit: "USD".into(),
                    amount_minor: amt,
                    dimensions: Vec::new(),
                },
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 1,
                    account: "2100".into(),
                    side: PostingSide::Credit,
                    unit: "USD".into(),
                    amount_minor: amt,
                    dimensions: Vec::new(),
                },
            ],
        });
    }
    out
}

fn format_usd_cents(cents: i128) -> String {
    let neg = cents < 0;
    let abs = cents.unsigned_abs();
    let whole = abs / 100;
    let frac = abs % 100;
    if neg {
        format!("-{whole}.{frac:02} USD")
    } else {
        format!("{whole}.{frac:02} USD")
    }
}

fn run_fa_site_three_months(
    automaton: &PostingAutomaton,
    book: &BookRow,
    movements_per_month: usize,
    base_cents: i128,
) -> (Vec<Digest32>, usize) {
    let periods = [
        ("2027-P01", "2027-01-31"),
        ("2027-P02", "2027-02-28"),
        ("2027-P03", "2027-03-31"),
    ];
    let mut seen_keys = BTreeSet::new();
    let mut replay_digests = Vec::new();
    let mut total_workpapers = 0_usize;

    for (idx, (period, eff_date)) in periods.iter().enumerate() {
        let month_idx = (idx + 1) as u32;
        let movements =
            build_synthetic_movements(&book.site, month_idx, movements_per_month, base_cents);
        let expected_debit_total: i128 = movements
            .iter()
            .flat_map(|m| &m.lines)
            .filter(|l| l.side == PostingSide::Debit)
            .map(|l| l.amount_minor)
            .sum();
        let req = FoldSlotRequest {
            book_id: book.book_id.clone(),
            slot_kind: "extsub".into(),
            site_id: book.site.clone(),
            family_or_step: "cost".into(),
            period: (*period).into(),
            generation: 0,
            effective_date: (*eff_date).into(),
            feed: format!("fmine:{}:cost", book.site),
            unit_decimals: BTreeMap::from([("USD".into(), 2)]),
            granularity: FoldGranularity::PerMovementSlice,
        };
        let folded = fold_slot(&req, &movements).expect("fold_slot succeeds");
        assert!(
            folded.was_split,
            "{} {period}: {} movements must split under 128-row cap",
            book.site, movements_per_month
        );
        let folded_debits: i128 = folded
            .total_folded_by_leg
            .iter()
            .filter(|(k, _)| k.side == PostingSide::Debit)
            .map(|(_, v)| *v)
            .sum();
        let folded_credits: i128 = folded
            .total_folded_by_leg
            .iter()
            .filter(|(k, _)| k.side == PostingSide::Credit)
            .map(|(_, v)| *v)
            .sum();
        assert_eq!(folded_debits, expected_debit_total);
        assert_eq!(folded_credits, expected_debit_total);

        for (part_idx, batch) in folded.batches.iter().enumerate() {
            assert!(
                (1..=MAX_DETAIL_ROWS).contains(&batch.rows.len()),
                "Workpaper {} rows={} exceeds 128",
                batch.idempotency_key,
                batch.rows.len()
            );
            assert!(
                (1..=MAX_SUMMARY_LEGS).contains(&batch.summary_legs.len()),
                "Workpaper {} legs={} exceeds 32",
                batch.idempotency_key,
                batch.summary_legs.len()
            );
            assert!(
                batch.fa_wire_bytes <= 8_192,
                "Workpaper {} wire_bytes={} exceeds 8192",
                batch.idempotency_key,
                batch.fa_wire_bytes
            );
            let verified_digest = verify_folded_batch(batch).expect("PO-BULL-3 batch verify");
            assert_eq!(verified_digest, batch.batch_digest);
            let encoded = encode_fmt_post_1(batch).expect("encode FMT-POST-1");
            let decoded = decode_fmt_post_1(&encoded).expect("decode FMT-POST-1");
            assert_eq!(decoded, *batch, "FMT-POST-1 round-trip exact");
            assert!(
                seen_keys.insert(batch.idempotency_key.clone()),
                "duplicate idempotency key {}",
                batch.idempotency_key
            );

            // Trunk guard admits BridgePost on FA-mode books and generates exact command.
            let intent = TrunkPostIntent {
                book_id: book.book_id.clone(),
                period: (*period).into(),
                idempotency_key: batch.idempotency_key.clone(),
                intent_path: "-".into(),
                workpaper_digest: batch.batch_digest.0,
            };
            plan_trunk_post(book, TrunkChannel::BridgePost, &intent)
                .expect("FA-mode trunk_guard permits BridgePost");

            // Automaton lifecycle (normal path + crash-recovery indeterminate path on part 0).
            let events: &[&str] = if part_idx == 0 && idx == 1 {
                &[
                    "prepare",
                    "import",
                    "review",
                    "dry_run",
                    "commit_timeout",
                    "reconcile_absent",
                    "prepare",
                    "import",
                    "review",
                    "dry_run",
                    "commit_ok",
                ]
            } else if part_idx == 0 && idx == 2 {
                &[
                    "prepare",
                    "import",
                    "review",
                    "dry_run",
                    "commit_timeout",
                    "reconcile_committed",
                ]
            } else {
                &["prepare", "import", "review", "dry_run", "commit_ok"]
            };
            let runtime = automaton
                .replay(AutomatonMode::Fa, events)
                .expect("FA automaton replay succeeds");
            assert_eq!(runtime.state, "Committed");
            assert_eq!(
                runtime.live_originals, 1,
                "PO-BULL-1: exactly one live Original per slot"
            );
            assert!(
                runtime.obligations.all_conserved(),
                "obligations conserved after close"
            );

            replay_digests.push(batch.batch_digest);
            total_workpapers += 1;
        }
    }
    (replay_digests, total_workpapers)
}

/// GATE-POST-01 (`BD-218`): 3 sites (2 FA-mode + 1 ERP SAP-mirror mode) × 3 months synthetic close.
/// Verifies zero duplicates, every Workpaper ≤ 128 rows / 32 legs / 8 KiB, byte-identical replay
/// digests, automaton conservation, ERP I1/I2/I3 enforcement, and closed-period drift handling.
#[test]
fn test_gate_post_01_three_sites_three_months_synthetic_close() {
    let automaton = PostingAutomaton::load_from_root(&workspace_root()).expect("load posting.toml");
    let a1 = check_a1(&automaton).expect("A1 static verification passes");
    assert!(a1.states_total >= 10 && a1.transitions_total >= 20);

    let site1 = BookRow {
        book_id: "AU01".into(),
        site: "GOLD1".into(),
        legal_entity: "SYN-AU1".into(),
        ledger_of_record: LedgerOfRecord::Fa,
    };
    let site2 = BookRow {
        book_id: "PG02".into(),
        site: "POLY2".into(),
        legal_entity: "SYN-PG2".into(),
        ledger_of_record: LedgerOfRecord::Fa,
    };
    let site3_erp = BookRow {
        book_id: "SP03".into(),
        site: "SAP3".into(),
        legal_entity: "SYN-SAP3".into(),
        ledger_of_record: LedgerOfRecord::Erp("sap".into()),
    };

    // Sites 1 & 2 (FA-mode): 150 and 140 movements/month × 3 months, checked twice for replay identity.
    let (s1_digests_a, s1_wps) = run_fa_site_three_months(&automaton, &site1, 150, 50_000);
    let (s1_digests_b, _) = run_fa_site_three_months(&automaton, &site1, 150, 50_000);
    assert_eq!(
        s1_digests_a, s1_digests_b,
        "Site 1 replay must be byte-identical"
    );
    assert!(s1_wps >= 6);

    let (s2_digests_a, s2_wps) = run_fa_site_three_months(&automaton, &site2, 140, 75_000);
    let (s2_digests_b, _) = run_fa_site_three_months(&automaton, &site2, 140, 75_000);
    assert_eq!(
        s2_digests_a, s2_digests_b,
        "Site 2 replay must be byte-identical"
    );
    assert!(s2_wps >= 6);

    // Site 3 (ERP SAP-mirror mode): verify I3 refusal of direct FA posting, then run 3 months
    // through origin-token handoff, SAP mirror posting, I1 assert-balance, I2 matching, and
    // closed-period re-extraction drift adjustment.
    let forbidden_intent = TrunkPostIntent {
        book_id: site3_erp.book_id.clone(),
        period: "FY2027-P01".into(),
        idempotency_key: "fmine1:SP03:extsub:SAP3:cost:2027-P01:g0".into(),
        intent_path: "-".into(),
        workpaper_digest: [7; 32],
    };
    let i3_err = plan_trunk_post(&site3_erp, TrunkChannel::BridgePost, &forbidden_intent)
        .expect_err("I3: ERP book must refuse BridgePost");
    assert_eq!(i3_err.code, "FMINE-REF-101");

    let mut erp_slot_bad = automaton.new_slot(AutomatonMode::Erp);
    for ev in ["prepare", "import", "review"] {
        automaton.step(&mut erp_slot_bad, ev).unwrap();
    }
    assert!(
        automaton.step(&mut erp_slot_bad, "dry_run").is_err(),
        "I3: ERP automaton mode forbids dry_run"
    );

    let profile = SiteExtractProfile::new("XBLNR", "ZFM").unwrap();
    let mut token_reg = TokenRegistry::new();
    let mut erp_book = InProcessErpBook::new(site3_erp.clone(), "USD").unwrap();
    let mut workpaper_oids = BTreeMap::new();
    let erp_periods = [
        ("FY2027-P01", "2027-01-31", 12_500_000_i128),
        ("FY2027-P02", "2027-02-28", 13_200_000_i128),
        ("FY2027-P03", "2027-03-31", 14_100_000_i128),
    ];

    let mut p02_raw_rows = Vec::new();
    let mut p02_applied = None;
    let mut p02_wp = None;
    for (idx, (period, eff_date, mining_cents)) in erp_periods.iter().enumerate() {
        let wp_key = format!("fmine1:SP03:extsub:SAP3:cost:{period}:g0");
        let wp_digest = sha256(wp_key.as_bytes()).0;
        let tok = issue_token(&site3_erp.book_id, &wp_key, wp_digest, &mut token_reg).unwrap();
        let wp = ReviewedWorkpaper {
            book_id: site3_erp.book_id.clone(),
            period: (*period).into(),
            idempotency_key: wp_key,
            workpaper_digest: wp_digest,
            token: tok.clone(),
            legs: vec![
                PostingLeg {
                    account: "6100".into(),
                    signed_minor: *mining_cents,
                },
                PostingLeg {
                    account: "2100".into(),
                    signed_minor: -*mining_cents,
                },
            ],
        };

        let erp_runtime = automaton
            .replay(
                AutomatonMode::Erp,
                &["prepare", "import", "review", "hand_off", "match_in_erp"],
            )
            .expect("ERP automaton lifecycle");
        assert_eq!(erp_runtime.state, "MatchedInErp");
        assert_eq!(erp_runtime.live_originals, 0);
        assert!(erp_runtime.obligations.all_conserved());

        let raw_rows = vec![
            RawSapExtractRow {
                book_id: site3_erp.book_id.clone(),
                company_code: "1000".into(),
                period: (*period).into(),
                doc_ref: format!("SAP-{idx}-1"),
                doc_type: "ZFM".into(),
                token_field: Some(tok.as_str().into()),
                account: "6100".into(),
                signed_minor: *mining_cents,
                reversed_doc_ref: None,
                sap_user_name: Some("PII_REDACTED_USER".into()),
            },
            RawSapExtractRow {
                book_id: site3_erp.book_id.clone(),
                company_code: "1000".into(),
                period: (*period).into(),
                doc_ref: format!("SAP-{idx}-1"),
                doc_type: "ZFM".into(),
                token_field: Some(tok.as_str().into()),
                account: "2100".into(),
                signed_minor: -*mining_cents,
                reversed_doc_ref: None,
                sap_user_name: Some("PII_REDACTED_USER".into()),
            },
        ];
        if idx == 1 {
            p02_raw_rows = raw_rows.clone();
            p02_wp = Some(wp.clone());
        }
        let sap_lines = ingest_raw_extract(&profile, raw_rows);
        let workpaper_oid = Digest32([(idx as u8) + 20; 32]);
        workpaper_oids.insert(wp.workpaper_digest, workpaper_oid);
        let mreport = match_period(&profile, &[wp], &sap_lines).unwrap();
        assert_eq!(mreport.items.len(), 1);
        assert_eq!(mreport.items[0].state, MatchState::Matched);

        let ext_oid = Digest32([(idx as u8) + 10; 32]);
        let mirror_req = MirrorPeriodRequest {
            book: &site3_erp,
            company_code: "1000",
            period,
            effective_date: eff_date,
            unit: "USD",
            generation: 0,
            extract_document_oid: ext_oid,
            entity: None,
            workpaper_fa_oids: &workpaper_oids,
            split_config: MirrorSplitConfig::default(),
        };
        let mirror_plan =
            plan_mirror_period(&mirror_req, &sap_lines, &mreport).expect("mirror period plan");
        assert_eq!(
            mirror_plan.entries[0].evidence_oids,
            [ext_oid, workpaper_oid]
        );
        let applied = erp_book
            .apply_mirror_plan(&mirror_plan)
            .expect("apply mirror plan");
        assert_eq!(applied.active_entry_keys.len(), 1);
        if idx == 1 {
            p02_applied = Some(applied.clone());
        }
        // Idempotent replay of exact mirror plan posts zero duplicate entries.
        let replay_applied = erp_book
            .apply_mirror_plan(&mirror_plan)
            .expect("idempotent mirror replay");
        assert_eq!(replay_applied.active_entry_keys.len(), 1);

        let cert = erp_book
            .certify_period_i1_i2_i3(period, &mirror_plan.expected_tb, &mreport, ext_oid, true)
            .expect("I1/I2/I3 exact 0-cent certification");
        assert!(cert.i1_holds);
        assert!(cert.i2_accounting_identity_holds);
        assert!(cert.i2_closed);
        assert!(cert.i3_holds);
        // +-1 minor unit off must refuse with FA-REF-140.
        let ref140 = erp_book
            .assert_balance(period, "6100", mirror_plan.expected_tb["6100"] + 1, ext_oid)
            .expect_err("I1 must refuse +1 cent drift");
        assert_eq!(ref140.code, "FA-REF-140");
    }

    // Closed-period re-extraction drift on P02 produces an adjusting delta without modifying closed P02.
    erp_book.set_period_state("FY2027-P02", FaPeriodState::Closed);
    let mut drifted_p02 = p02_raw_rows;
    drifted_p02[0].signed_minor += 50_000;
    drifted_p02[1].signed_minor -= 50_000;
    let drifted_lines = ingest_raw_extract(&profile, drifted_p02);
    let drifted_mreport = match_period(&profile, &[p02_wp.unwrap()], &drifted_lines).unwrap();
    let drifted_req = MirrorPeriodRequest {
        book: &site3_erp,
        company_code: "1000",
        period: "FY2027-P02",
        effective_date: "2027-02-28",
        unit: "USD",
        generation: 1,
        extract_document_oid: Digest32([0xB2; 32]),
        entity: None,
        workpaper_fa_oids: &workpaper_oids,
        split_config: MirrorSplitConfig::default(),
    };
    let action = plan_mirror_reextract(
        &drifted_req,
        FaPeriodState::Closed,
        &p02_applied.unwrap(),
        &drifted_lines,
        &drifted_mreport,
    )
    .unwrap();
    let ReextractAction::PostAdjustingDelta {
        adjusting_entry, ..
    } = action
    else {
        panic!("closed ERP period must plan an adjustment");
    };
    assert_eq!(
        adjusting_entry.evidence_oids,
        [drifted_req.extract_document_oid]
    );
}

/// GATE-BULL-02 / PO-BULL-4 (`BD-221`): synthetic FA book certified activity replays through the
/// token-bound read bridge + digest-approved `AccountCostMap` and reproduces `aisc@wgc-2018`
/// (by-product), `aisc.co_product@wgc-2018` (co-product), `aic@wgc-2018` (all-in), and legacy
/// `aisc@wgc-2013` (superseded by 2018) to exact `$0.00/oz` (strictly within `$0.01/oz`), with
/// exact cross-variant bridge closure across 3 consecutive months.
#[test]
fn test_gate_bull_02_synthetic_fa_book_reproduces_aisc_variants_to_one_cent() {
    let registry = bundled_registry().expect("bundled metrics registry");
    let native_book = [0xA5_u8; 16];
    let book_hex = "a5".repeat(16);
    let book = BookRow {
        book_id: "AU01".into(),
        site: "GOLD1".into(),
        legal_entity: "SYN-AU1".into(),
        ledger_of_record: LedgerOfRecord::Fa,
    };

    struct SyntheticMonthBook<'a> {
        month_num: u8,
        period: &'a str,
        sold_oz: i128,
        mining: i128,
        ga: i128,
        royalties: i128,
        tcr: i128,
        sust_capex: i128,
        sust_strip: i128,
        sust_leases: i128,
        credits: i128,
        nonsust_capex: i128,
        nonsust_expl: i128,
    }

    // Three monthly synthetic FA trial-balance snapshots (all exact USD cents, balanced debits == credits).
    let months = [
        SyntheticMonthBook {
            month_num: 1,
            period: "FY2027-P01",
            sold_oz: 10_000,
            mining: 850_000_000,
            ga: 120_000_000,
            royalties: 65_000_000,
            tcr: 45_000_000,
            sust_capex: 210_000_000,
            sust_strip: 95_000_000,
            sust_leases: 25_000_000,
            credits: 85_000_000,
            nonsust_capex: 150_000_000,
            nonsust_expl: 40_000_000,
        },
        SyntheticMonthBook {
            month_num: 2,
            period: "FY2027-P02",
            sold_oz: 12_500,
            mining: 1_025_000_000,
            ga: 135_000_000,
            royalties: 80_000_000,
            tcr: 55_000_000,
            sust_capex: 260_000_000,
            sust_strip: 115_000_000,
            sust_leases: 30_000_000,
            credits: 95_000_000,
            nonsust_capex: 180_000_000,
            nonsust_expl: 45_000_000,
        },
        SyntheticMonthBook {
            month_num: 3,
            period: "FY2027-P03",
            sold_oz: 11_250,
            mining: 945_000_000,
            ga: 128_000_000,
            royalties: 72_000_000,
            tcr: 51_000_000,
            sust_capex: 240_000_000,
            sust_strip: 104_000_000,
            sust_leases: 27_000_000,
            credits: 90_000_000,
            nonsust_capex: 165_000_000,
            nonsust_expl: 37_500_000,
        },
    ];

    let gold_share = ExactQty::new(72, 100).unwrap();
    let cx = Cx::ambient_root()
        .open::<NodeRegion>()
        .open::<FinanceBridgeRegion>();

    let mut qtr_sold_oz = 0_i128;
    let mut qtr_byprod_cents = 0_i128;
    let mut qtr_gross_cents = 0_i128;
    let mut qtr_aic_cents = 0_i128;

    for SyntheticMonthBook {
        month_num,
        period,
        sold_oz,
        mining,
        ga,
        royalties,
        tcr,
        sust_capex,
        sust_strip,
        sust_leases,
        credits,
        nonsust_capex,
        nonsust_expl,
    } in months
    {
        let total_debits = mining
            + ga
            + royalties
            + tcr
            + sust_capex
            + sust_strip
            + sust_leases
            + nonsust_capex
            + nonsust_expl;
        let ap_credit = total_debits - credits;
        assert!(ap_credit > 0);
        let cert = Digest32([month_num.wrapping_mul(17); 32]);
        let known_at = u64::from(month_num) * 10;

        let rows_json = format!(
            concat!(
                r#"{{"code":"6100","type":"Expense","debits":"{d6100}","credits":"0.00 USD","net":"{d6100}"}},"#,
                r#"{{"code":"6200","type":"Expense","debits":"{d6200}","credits":"0.00 USD","net":"{d6200}"}},"#,
                r#"{{"code":"6300","type":"Expense","debits":"{d6300}","credits":"0.00 USD","net":"{d6300}"}},"#,
                r#"{{"code":"6400","type":"Expense","debits":"{d6400}","credits":"0.00 USD","net":"{d6400}"}},"#,
                r#"{{"code":"6500","type":"Expense","debits":"{d6500}","credits":"0.00 USD","net":"{d6500}"}},"#,
                r#"{{"code":"6600","type":"Expense","debits":"{d6600}","credits":"0.00 USD","net":"{d6600}"}},"#,
                r#"{{"code":"6700","type":"Expense","debits":"{d6700}","credits":"0.00 USD","net":"{d6700}"}},"#,
                r#"{{"code":"4900","type":"Revenue","debits":"0.00 USD","credits":"{c4900}","net":"{n4900}"}},"#,
                r#"{{"code":"7100","type":"Expense","debits":"{d7100}","credits":"0.00 USD","net":"{d7100}"}},"#,
                r#"{{"code":"7200","type":"Expense","debits":"{d7200}","credits":"0.00 USD","net":"{d7200}"}},"#,
                r#"{{"code":"2100","type":"Liability","debits":"0.00 USD","credits":"{c2100}","net":"{n2100}"}}"#,
            ),
            d6100 = format_usd_cents(mining),
            d6200 = format_usd_cents(ga),
            d6300 = format_usd_cents(royalties),
            d6400 = format_usd_cents(tcr),
            d6500 = format_usd_cents(sust_capex),
            d6600 = format_usd_cents(sust_strip),
            d6700 = format_usd_cents(sust_leases),
            c4900 = format_usd_cents(credits),
            n4900 = format_usd_cents(-credits),
            d7100 = format_usd_cents(nonsust_capex),
            d7200 = format_usd_cents(nonsust_expl),
            c2100 = format_usd_cents(ap_credit),
            n2100 = format_usd_cents(-ap_credit),
        );
        let reply_json = format!(
            r#"{{"v":1,"event":"trial_balance","book":"{book_hex}","certificate":"{cert}","coordinate":{{"branch":"trunk","known_at":{known_at},"effective":"period:{period}"}},"data":{{"periods":["{period}"],"known_at":{known_at},"effective_through":null,"activity":true,"mode":"activity","balanced":true,"dimension":null,"rows":[{rows_json}],"unit_totals":[{{"unit":"USD","debits":"{tot}","credits":"{tot}"}}]}}}}"#,
            tot = format_usd_cents(total_debits),
        );

        let stub = RemoveFileOnDrop(std::env::temp_dir().join(format!(
            "fmine-fa-bull02-{}-{}-m{month_num}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        )));
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = --json ] && [ \"$2\" = replay ] && [ \"$3\" = 'C:{cert}' ] || exit 1\nprintf '%s\\n' '{reply_json}'\n"
        );
        fs::write(&stub.0, script).unwrap();
        fs::set_permissions(&stub.0, fs::Permissions::from_mode(0o700)).unwrap();

        let endpoint = FaDaemon::token_bound(
            &stub.0,
            Path::new("/synthetic/fa-book"),
            Path::new("/synthetic/fa-token"),
            FaBuild::Release,
        )
        .unwrap();
        let expectation = ActivityExpectation {
            native_book,
            period,
            known_at,
            certificate: cert,
        };
        let activity = replay_certified_activity(&cx, &endpoint, &book, expectation)
            .expect("certified FA replay succeeds");
        assert_eq!(activity.rows().len(), 11);

        let map = aisc_january::cost_map(native_book, period);

        let scope = Scope {
            issuer: "synthetic".into(),
            subject: "GOLD1".into(),
            period: Period {
                year: 2027,
                first_month: month_num,
                last_month: month_num,
            },
            ownership: Ownership::Full,
            basis: "USD accrual".into(),
        };
        let make_claim = |val: CostValue| {
            let input = CostInput {
                scope: scope.clone(),
                value: val,
            };
            let tag = input.canonical_tag();
            let add = input.additivity();
            Claim::new(
                claims::INPUT_METRIC,
                input,
                &tag,
                Representation::Deterministic,
                SpatialSupport::PeriodAggregate,
                add,
                EvidenceClass::Assumed,
                EpistemicStatus::KnownUnknown(KuKind::Parametric),
                KnowledgeState::Known,
                Confidentiality::public(),
                Vec::new(),
                Vec::new(),
                vec![SourceAnchor::new(
                    "synthetic-sales",
                    [month_num; 32],
                    period,
                )],
            )
        };

        let eval_variant = |def_id: &str, share: Option<ExactQty>| {
            let rule_claim = make_claim(CostValue::Rule {
                definition: def_id.into(),
                definition_tag: claims::definition_tag(&registry, def_id).unwrap(),
                complete: true,
            });
            let mut basis = vec![
                rule_claim.clone(),
                make_claim(CostValue::SoldOunces(ExactQty::from_integer(sold_oz))),
            ];
            if let Some(s) = share {
                basis.push(make_claim(CostValue::GoldShare(s)));
            }
            let approved_sha = sha256(&map.binding_bytes(&rule_claim.value));
            evaluate_certified_activity(
                &registry,
                &activity,
                &map,
                approved_sha,
                &basis,
                &Confidentiality::internal(),
            )
            .expect("evaluate_certified_activity succeeds")
        };

        // Tampered approval digest must refuse with FMINE-REF-505.
        let bad_rule = make_claim(CostValue::Rule {
            definition: "aisc@wgc-2018".into(),
            definition_tag: claims::definition_tag(&registry, "aisc@wgc-2018").unwrap(),
            complete: true,
        });
        let bad_err = evaluate_certified_activity(
            &registry,
            &activity,
            &map,
            Digest32([0xFF; 32]),
            &[
                bad_rule,
                make_claim(CostValue::SoldOunces(ExactQty::from_integer(sold_oz))),
            ],
            &Confidentiality::internal(),
        )
        .expect_err("tampered approval hash must refuse");
        assert_eq!(bad_err.code, "FMINE-REF-505");

        let gross_aisc_cents =
            mining + ga + royalties + tcr + sust_capex + sust_strip + sust_leases;
        let byprod_aisc_cents = gross_aisc_cents - credits;
        let byprod_2013_cents = byprod_aisc_cents - sust_leases;
        let nonsust_cents = nonsust_capex + nonsust_expl;
        let aic_cents = byprod_aisc_cents + nonsust_cents;

        let expected_byprod = ExactQty::new(byprod_aisc_cents, 100 * sold_oz).unwrap();
        if month_num == 1 {
            aisc_january::review(|draft| {
                // A plan must never enter the retained trial-balance path.
                assert!(draft.export("test-revision").is_err());
                let packet = draft.export_calendar_draft("test-revision").unwrap();
                let hashes: Vec<_> = packet.files.values().map(|file| sha256(file)).collect();
                let root = fmine_object::merkle::fanout16_root(&hashes);
                let expected = format!(
                    "aisc@wgc-2018|{root}|USD/oz-sold|{}/{}",
                    expected_byprod.num(),
                    expected_byprod.den()
                );
                assert_eq!(
                    packet.certificate.output_digest,
                    sha256(expected.as_bytes())
                );
                assert_eq!(packet.files["sold.oz"], sold_oz.to_string().as_bytes());
                let mut movements = draft.movements.to_vec();
                movements[0].lines[0]
                    .dimensions
                    .push(fmine_fa_bridge::DimensionTag {
                        kind_id: 1,
                        key: "area".into(),
                        value: "north".into(),
                    });
                let scoped = fmine_fa_bridge::cost_activity::audit::AiscReview {
                    movements: &movements,
                    ..draft
                };
                assert!(scoped.export_calendar_draft("test-revision").is_err());
                let mut changed = draft.reply.to_vec();
                let date = changed
                    .windows(10)
                    .position(|w| w == b"2027-01-31")
                    .unwrap();
                changed[date + 9] = b'0';
                let mut altered = fmine_fa_bridge::cost_activity::audit::AiscReview {
                    reply: &changed,
                    ..draft
                };
                assert_eq!(
                    altered
                        .export_calendar_draft("test-revision")
                        .err()
                        .unwrap()
                        .code,
                    "FMINE-REF-505"
                );
                altered.reply_sha256 = sha256(&changed);
                assert_eq!(
                    altered
                        .export_calendar_draft("test-revision")
                        .err()
                        .unwrap()
                        .code,
                    "FMINE-REF-105"
                );
                let mut wrong = draft;
                wrong.expected.known_at += 1;
                assert!(wrong.export_calendar_draft("test-revision").is_err());
            });
        }
        let expected_2013 = ExactQty::new(byprod_2013_cents, 100 * sold_oz).unwrap();
        let expected_gross = ExactQty::new(gross_aisc_cents, 100 * sold_oz).unwrap();
        let expected_coprod = expected_gross.checked_mul(gold_share).unwrap();
        let expected_aic = ExactQty::new(aic_cents, 100 * sold_oz).unwrap();
        let expected_credits_per_oz = ExactQty::new(credits, 100 * sold_oz).unwrap();
        let expected_nonsust_per_oz = ExactQty::new(nonsust_cents, 100 * sold_oz).unwrap();
        let expected_leases_per_oz = ExactQty::new(sust_leases, 100 * sold_oz).unwrap();

        let r_byprod = eval_variant("aisc@wgc-2018", None);
        let r_coprod = eval_variant("aisc.co_product@wgc-2018", Some(gold_share));
        let r_aic = eval_variant("aic@wgc-2018", None);
        let r_2013 = eval_variant("aisc@wgc-2013", None);

        let byprod_rate = r_byprod.cost().claim().value.usd_per_unit;
        let coprod_rate = r_coprod.cost().claim().value.usd_per_unit;
        let aic_rate = r_aic.cost().claim().value.usd_per_unit;
        let legacy_rate = r_2013.cost().claim().value.usd_per_unit;

        // Exact rational match ($0.00/oz error, strictly within $0.01/oz GATE-BULL-02 tolerance).
        assert_eq!(byprod_rate, expected_byprod, "{period} by-product AISC");
        assert_eq!(coprod_rate, expected_coprod, "{period} co-product AISC");
        assert_eq!(aic_rate, expected_aic, "{period} AIC");
        assert_eq!(
            legacy_rate, expected_2013,
            "{period} wgc-2013 AISC (ex-leases)"
        );
        assert_eq!(
            r_2013.cost().claim().value.superseded_by.as_deref(),
            Some("aisc@wgc-2018"),
            "INV-013: wgc-2013 retains supersession pointer"
        );
        // Exact bridge closure across all four variants.
        assert_eq!(
            byprod_rate.checked_sub(legacy_rate).unwrap(),
            expected_leases_per_oz,
            "FAQ 19 lease bridge: wgc-2018 - wgc-2013 == sustaining leases / oz"
        );
        assert_eq!(
            byprod_rate.checked_add(expected_credits_per_oz).unwrap(),
            expected_gross
        );
        assert_eq!(
            aic_rate.checked_sub(byprod_rate).unwrap(),
            expected_nonsust_per_oz
        );
        assert_eq!(coprod_rate, expected_gross.checked_mul(gold_share).unwrap());

        qtr_sold_oz += sold_oz;
        qtr_byprod_cents += byprod_aisc_cents;
        qtr_gross_cents += gross_aisc_cents;
        qtr_aic_cents += aic_cents;
    }

    // Quarterly aggregate check over the 3-month ERP-mirror certified balance reproduces AISC to $0.00/oz.
    let q_scope = Scope {
        issuer: "synthetic".into(),
        subject: "GOLD1".into(),
        period: Period {
            year: 2027,
            first_month: 1,
            last_month: 3,
        },
        ownership: Ownership::Full,
        basis: "USD accrual".into(),
    };
    let q_claim = |val: CostValue| {
        let input = CostInput {
            scope: q_scope.clone(),
            value: val,
        };
        let tag = input.canonical_tag();
        let add = input.additivity();
        Claim::new(
            claims::INPUT_METRIC,
            input,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            add,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Known,
            Confidentiality::internal(),
            Vec::new(),
            Vec::new(),
            vec![SourceAnchor::new("synthetic-q1-tb", [0x33; 32], "Q1-2027")],
        )
    };
    let q_inputs = [
        q_claim(CostValue::Rule {
            definition: "aisc@wgc-2018".into(),
            definition_tag: claims::definition_tag(&registry, "aisc@wgc-2018").unwrap(),
            complete: true,
        }),
        q_claim(CostValue::SoldOunces(ExactQty::from_integer(qtr_sold_oz))),
        q_claim(CostValue::Line {
            item: "on_site_mining_costs".into(),
            amount: Money::from_minor(Currency::USD, qtr_gross_cents * (Money::SCALE / 100)),
        }),
        q_claim(CostValue::Line {
            item: "by_product_credits".into(),
            amount: Money::from_minor(
                Currency::USD,
                (qtr_gross_cents - qtr_byprod_cents) * (Money::SCALE / 100),
            ),
        }),
    ];
    let q_receipt = claims::evaluate(&registry, &q_inputs).expect("Q1 aggregate AISC");
    assert_eq!(
        q_receipt.claim().value.usd_per_unit,
        ExactQty::new(qtr_byprod_cents, 100 * qtr_sold_oz).unwrap()
    );
    assert!(qtr_aic_cents > qtr_byprod_cents);
}
