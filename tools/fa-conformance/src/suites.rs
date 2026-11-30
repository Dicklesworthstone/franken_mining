//! Live `INT-FA-001` (`FA-ACC-01`..`FA-ACC-14`) conformance test implementations (`BD-213`,
//! `ADR-ERP-MIRROR-01`, plan §21.3.7).

use std::fs;
use std::path::PathBuf;

use crate::fa_client::{CmdResult, FaRunner, FadGuard, TempDirGuard, write_file};
use crate::json::JsonVal;

/// Strict, non-inflating verdict for each `FA-ACC-*` acceptance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Partial,
    PendingUpstream,
    PendingReleaseScale,
    Fail,
}

impl Verdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Partial => "PARTIAL",
            Self::PendingUpstream => "PENDING_UPSTREAM",
            Self::PendingReleaseScale => "PENDING_RELEASE_SCALE",
            Self::Fail => "FAIL",
        }
    }
}

/// Result of one `FA-ACC-*` conformance test.
#[derive(Debug, Clone)]
pub struct AccResult {
    pub id: &'static str,
    pub title: &'static str,
    pub verdict: Verdict,
    pub evidence: String,
    pub metrics: Vec<(String, String)>,
}

/// Runtime parameters controlling optional heavy campaigns (`FA-ACC-09` and `FA-ACC-12`).
#[derive(Debug, Clone)]
pub struct SuiteConfig {
    pub crash_seeds: usize,
    pub scale_entries: usize,
    pub scale_summaries: usize,
    pub scale_probe: usize,
    pub release_verified: bool,
}

impl Default for SuiteConfig {
    fn default() -> Self {
        Self {
            crash_seeds: 5,
            scale_entries: 0,
            scale_summaries: 0,
            scale_probe: 20,
            release_verified: false,
        }
    }
}

/// Runs all 14 `FA-ACC-01..14` live conformance tests and returns results in canonical ID order.
pub fn run_all(runner: &mut FaRunner, cfg: &SuiteConfig) -> Vec<AccResult> {
    // Also exercise read-only discovery verb so FA-ACC-01 audits it too.
    let _ = runner.fa_global(&["capabilities"]);

    let r02 = run_fa_acc_02_and_03(runner);
    let r04 = run_fa_acc_04(runner);
    let r05 = run_fa_acc_05(runner);
    let r06 = run_fa_acc_06(runner);
    let (r07, r08) = run_fa_acc_07_and_08(runner);
    let r09 = run_fa_acc_09(runner, cfg);
    let r10 = run_fa_acc_10(runner);
    let r11 = run_fa_acc_11(runner);
    let r12 = run_fa_acc_12(runner, cfg);
    let r13 = run_fa_acc_13(runner);
    let r14 = run_fa_acc_14(runner);

    // Evaluate FA-ACC-01 LAST so it audits every single `fa --json` call executed above.
    let r01 = evaluate_fa_acc_01(runner);

    vec![
        r01, r02.0, r02.1, r04, r05, r06, r07, r08, r09, r10, r11, r12, r13, r14,
    ]
}

fn evaluate_fa_acc_01(runner: &FaRunner) -> AccResult {
    let audit = &runner.audit;
    let exit_summary = audit
        .exit_code_counts
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(", ");
    let verbs_count = audit.verbs_exercised.len();
    let verdict = if audit.total_calls > 0 && audit.violations.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Fail
    };
    let evidence = if audit.violations.is_empty() {
        format!(
            "All {} live `fa --json` invocations across {} distinct verb(s) emitted valid v1 robot NDJSON envelopes and allowed exits [{}] (exit 1 count = 0).",
            audit.total_calls, verbs_count, exit_summary
        )
    } else {
        format!(
            "{} envelope/exit violation(s) in {} calls: {}",
            audit.violations.len(),
            audit.total_calls,
            audit.violations.join("; ")
        )
    };
    AccResult {
        id: "FA-ACC-01",
        title: "Robot NDJSON envelope & exit dictionary (0, 2..8; never 1)",
        verdict,
        evidence,
        metrics: vec![
            ("calls_audited".to_string(), audit.total_calls.to_string()),
            ("distinct_verbs".to_string(), verbs_count.to_string()),
            ("exit_counts".to_string(), exit_summary),
        ],
    }
}

struct TestBook {
    _guard: TempDirGuard,
    root: PathBuf,
    book: PathBuf,
    reviewed_invoice_oid: String,
}

fn setup_test_book(runner: &mut FaRunner, tag: &str) -> Result<TestBook, String> {
    let guard = TempDirGuard::new(tag)?;
    let root = guard.path().to_path_buf();
    let book = root.join("book");

    let r = runner.fa_book(
        &book,
        &[
            "book",
            "create",
            "--name",
            "Synthetic Mine Co",
            "--base-unit",
            "USD",
            "--time-zone",
            "UTC",
        ],
        None,
    )?;
    if r.exit_code != 0 {
        return Err(format!(
            "book create failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }

    let chart_path = write_file(
        &root.join("chart.json"),
        r#"{"accounts":[
            {"code":"1000","name":"Cash","type":"Asset","leaf":true,"unit":"USD"},
            {"code":"1200","name":"Ore Inventory","type":"Asset","leaf":true,"unit":"USD"},
            {"code":"1210","name":"Commodity Inventory","type":"Asset","leaf":true,"unit":"BTC"},
            {"code":"5000","name":"Mining Cost","type":"Expense","leaf":true,"unit":"USD"}
        ]}"#,
    )?;
    let r = runner.fa_book(&book, &["chart", "import", &chart_path], None)?;
    if r.exit_code != 0 {
        return Err(format!(
            "chart import failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }

    let r = runner.fa_book(&book, &["period", "create", "--fiscal-year", "2026"], None)?;
    if r.exit_code != 0 {
        return Err(format!(
            "period create failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }

    let r = runner.fa_book(&book, &["period", "open", "FY2026-P03"], None)?;
    if r.exit_code != 0 {
        return Err(format!(
            "period open failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }

    // Retain a synthetic third-party evidence document uploaded by uploader_alice and reviewed by
    // reviewer_jane so entries satisfy FA-INV-05 independent evidence rules.
    let inv_path = write_file(
        &root.join("weighbridge_ticket.txt"),
        "Synthetic weighbridge summary ticket #001 (test fixture only)",
    )?;
    let r = runner.fa_book(
        &book,
        &[
            "document",
            "add",
            &inv_path,
            "--kind",
            "Invoice",
            "--mime",
            "text/plain",
            "--as",
            "uploader_alice",
        ],
        None,
    )?;
    if r.exit_code != 0 {
        return Err(format!(
            "document add failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }
    let oid = r
        .first_data()
        .and_then(|d| d.get("oid"))
        .and_then(JsonVal::as_str)
        .ok_or_else(|| "missing document oid".to_string())?
        .to_string();

    let r = runner.fa_book(
        &book,
        &[
            "document",
            "attest",
            "review",
            &oid,
            "--as",
            "reviewer_jane",
        ],
        None,
    )?;
    if r.exit_code != 0 {
        return Err(format!(
            "attest review failed (exit {}): {}",
            r.exit_code, r.stderr
        ));
    }

    Ok(TestBook {
        _guard: guard,
        root,
        book,
        reviewed_invoice_oid: oid,
    })
}

fn run_fa_acc_02_and_03(runner: &mut FaRunner) -> (AccResult, AccResult) {
    let tb = match setup_test_book(runner, "acc02_03") {
        Ok(b) => b,
        Err(e) => {
            return (
                fail("FA-ACC-02", "Identical PostBatch idempotency", e.clone()),
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };

    let batch_json = format!(
        r#"{{
            "idempotency_key": "fmine1:BK-USD:batch:NV01:2026-03:g0",
            "intents": [
                {{"class":"Original","effective_date":"2026-03-20","idempotency_key":"fmine1:BK-USD:m1","evidence":["D:{oid}"],
                  "legs":[{{"side":"debit","account":"1200","amount":"100.00 USD"}},{{"side":"credit","account":"1000","amount":"100.00 USD"}}]}},
                {{"class":"Original","effective_date":"2026-03-20","idempotency_key":"fmine1:BK-USD:m2","evidence":["D:{oid}"],
                  "legs":[{{"side":"debit","account":"5000","amount":"50.00 USD"}},{{"side":"credit","account":"1000","amount":"50.00 USD"}}]}}
            ]
        }}"#,
        oid = tb.reviewed_invoice_oid
    );
    let batch_path = match write_file(&tb.root.join("batch.json"), &batch_json) {
        Ok(p) => p,
        Err(e) => {
            return (
                fail("FA-ACC-02", "Identical PostBatch idempotency", e.clone()),
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };

    let first = match runner.fa_book(&tb.book, &["post", "--intent", &batch_path], None) {
        Ok(r) => r,
        Err(e) => {
            return (
                fail("FA-ACC-02", "Identical PostBatch idempotency", e.clone()),
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };
    let second = match runner.fa_book(&tb.book, &["post", "--intent", &batch_path], None) {
        Ok(r) => r,
        Err(e) => {
            return (
                fail("FA-ACC-02", "Identical PostBatch idempotency", e.clone()),
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };

    let d1 = first.first_data();
    let d2 = second.first_data();
    let rec1 = d1
        .and_then(|d| d.get("already_recorded"))
        .and_then(JsonVal::as_bool);
    let rec2 = d2
        .and_then(|d| d.get("already_recorded"))
        .and_then(JsonVal::as_bool);
    let out1 = d1.and_then(|d| d.get("outcome")).and_then(JsonVal::as_str);
    let out2 = d2.and_then(|d| d.get("outcome")).and_then(JsonVal::as_str);
    let seq_after_first = first
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);
    let seq_after_second = second
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);

    let vids1 = extract_member_vids(d1);
    let vids2 = extract_member_vids(d2);

    let r02 = if first.exit_code == 0
        && second.exit_code == 0
        && rec1 == Some(false)
        && rec2 == Some(true)
        && out1.is_some()
        && out1 == out2
        && vids1.len() == 2
        && vids1 == vids2
        && seq_after_first == seq_after_second
    {
        AccResult {
            id: "FA-ACC-02",
            title: "Identical PostBatch idempotency",
            verdict: Verdict::Pass,
            evidence: format!(
                "1st call already_recorded=false, 2nd call already_recorded=true; identical outcome {} and 2 member EntryRefs {:?}; known_at stayed {:?}.",
                out1.unwrap_or(""),
                vids1,
                seq_after_first
            ),
            metrics: vec![("member_count".to_string(), vids1.len().to_string())],
        }
    } else {
        fail(
            "FA-ACC-02",
            "Identical PostBatch idempotency",
            format!(
                "exits=({},{}), rec=({:?},{:?}), out=({:?},{:?}), vids=({:?},{:?})",
                first.exit_code, second.exit_code, rec1, rec2, out1, out2, vids1, vids2
            ),
        )
    };

    // FA-ACC-03: same batch key with altered member amount -> exit 6, nothing posted.
    let conflict_json = format!(
        r#"{{
            "idempotency_key": "fmine1:BK-USD:batch:NV01:2026-03:g0",
            "intents": [
                {{"class":"Original","effective_date":"2026-03-20","idempotency_key":"fmine1:BK-USD:m1","evidence":["D:{oid}"],
                  "legs":[{{"side":"debit","account":"1200","amount":"999.00 USD"}},{{"side":"credit","account":"1000","amount":"999.00 USD"}}]}}
            ]
        }}"#,
        oid = tb.reviewed_invoice_oid
    );
    let conflict_path = match write_file(&tb.root.join("batch_conflict.json"), &conflict_json) {
        Ok(p) => p,
        Err(e) => {
            return (
                r02,
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };
    let conflict = match runner.fa_book(&tb.book, &["post", "--intent", &conflict_path], None) {
        Ok(r) => r,
        Err(e) => {
            return (
                r02,
                fail(
                    "FA-ACC-03",
                    "Same batch key, different members -> exit 6",
                    e,
                ),
            );
        }
    };
    let seq_after_conflict = conflict
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);
    let rcode = conflict.refusal_code().unwrap_or("none").to_string();

    let r03 = if conflict.exit_code == 6 && seq_after_conflict == seq_after_first {
        AccResult {
            id: "FA-ACC-03",
            title: "Same batch key, different members -> exit 6",
            verdict: Verdict::Pass,
            evidence: format!(
                "Conflicting batch refused with {rcode} (exit 6); book known_at remained unchanged at {:?}.",
                seq_after_conflict
            ),
            metrics: vec![("refusal_code".to_string(), rcode)],
        }
    } else {
        fail(
            "FA-ACC-03",
            "Same batch key, different members -> exit 6",
            format!(
                "expected exit 6 and unchanged known_at {:?}, got exit {} ({rcode}), known_at {:?}",
                seq_after_first, conflict.exit_code, seq_after_conflict
            ),
        )
    };

    (r02, r03)
}

fn extract_member_vids(data: Option<&JsonVal>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(members) = data
        .and_then(|d| d.get("members"))
        .and_then(JsonVal::as_array)
    else {
        return out;
    };
    for m in members {
        if let (Some(vid), Some(dig)) = (
            m.get("vid").and_then(JsonVal::as_str),
            m.get("entry_digest").and_then(JsonVal::as_str),
        ) {
            out.push((vid.to_string(), dig.to_string()));
        }
    }
    out
}

fn build_subledger_json(feed: &str, batch_key: &str, rows_count: usize, balanced: bool) -> String {
    let mut rows = Vec::with_capacity(rows_count);
    for i in 0..rows_count {
        let is_debit = i % 2 == 0;
        let side = if is_debit { "debit" } else { "credit" };
        let acct = if is_debit { "1200" } else { "1000" };
        let amt = if !balanced && i == 0 {
            "50.00 USD"
        } else {
            "10.00 USD"
        };
        rows.push(format!(
            r#"{{"source_digest":"{:064x}","account":"{acct}","side":"{side}","amount":"{amt}"}}"#,
            i + 1
        ));
    }
    format!(
        r#"{{"feed":"{feed}","batch_key":"{batch_key}","effective_date":"2026-03-31","rows":[{}]}}"#,
        rows.join(",")
    )
}

fn run_fa_acc_04(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc04") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };

    // 1. Test 128-row detail directly (spec ceiling) and 110-row balanced detail (max even count under 8,192 B).
    let b128 = match write_file(
        &tb.root.join("sl128.json"),
        &build_subledger_json("f", "k128", 128, true),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let d128_path = tb.root.join("sl128.bin");
    let d128_str = d128_path.to_string_lossy().to_string();
    let res128 = match runner.fa_book(
        &tb.book,
        &["subledger", "detail", "--input", &b128, "--out", &d128_str],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };

    // Test 110 balanced rows (55 debits + 55 credits = 8,095 bytes <= 8,192 B) -> retain -> attest -> feed -> verify-feed.
    let b110 = match write_file(
        &tb.root.join("sl110.json"),
        &build_subledger_json("f", "k110", 110, true),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let d110_path = tb.root.join("sl110.bin");
    let d110_str = d110_path.to_string_lossy().to_string();
    let res110 = match runner.fa_book(
        &tb.book,
        &["subledger", "detail", "--input", &b110, "--out", &d110_str],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let bytes_110 = fs::metadata(&d110_path).map(|m| m.len()).unwrap_or(0);

    // Also probe 112 balanced rows directly so the exact wire-cap cliff is live-measured, not assumed.
    let b112 = match write_file(
        &tb.root.join("sl112.json"),
        &build_subledger_json("f", "k112", 112, true),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let d112_str = tb.root.join("sl112.bin").to_string_lossy().to_string();
    let res112 = match runner.fa_book(
        &tb.book,
        &["subledger", "detail", "--input", &b112, "--out", &d112_str],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let r112_code = res112.refusal_code().unwrap_or("none").to_string();

    // Choose the accepted detail artifact (128 if accepted, else 110) and push through feed + verify-feed.
    let accepted_detail_str = if res128.exit_code == 0 {
        &d128_str
    } else {
        &d110_str
    };
    let feed_verified = (|| -> Result<bool, String> {
        let doc = runner.fa_book(
            &tb.book,
            &[
                "document",
                "add",
                accepted_detail_str,
                "--kind",
                "Workpaper",
                "--mime",
                "application/vnd.franken.subledger-detail.v1",
                "--as",
                "uploader_alice",
            ],
            None,
        )?;
        if doc.exit_code != 0 {
            return Ok(false);
        }
        let oid = doc
            .first_data()
            .and_then(|d| d.get("oid"))
            .and_then(JsonVal::as_str)
            .ok_or_else(|| "missing detail doc oid".to_string())?
            .to_string();
        let rev = runner.fa_book(
            &tb.book,
            &[
                "document",
                "attest",
                "review",
                &oid,
                "--as",
                "reviewer_jane",
            ],
            None,
        )?;
        if rev.exit_code != 0 {
            return Ok(false);
        }
        let dref = format!("D:{oid}");
        let feed = runner.fa_book(
            &tb.book,
            &[
                "subledger",
                "feed",
                "--document",
                &dref,
                "--date",
                "2026-03-31",
                "--key",
                "fmine1:BK-USD:extsub:NV01:ore:2026-03:g0",
            ],
            None,
        )?;
        if feed.exit_code != 0 {
            return Ok(false);
        }
        let entry_vid = feed
            .first_data()
            .and_then(|d| d.get("vid"))
            .and_then(JsonVal::as_str)
            .unwrap_or("")
            .to_string();
        if entry_vid.is_empty() {
            return Ok(false);
        }
        let vf = runner.fa_book(&tb.book, &["subledger", "verify-feed", &entry_vid], None)?;
        Ok(vf.exit_code == 0)
    })()
    .unwrap_or(false);

    // 2. Test 129 rows -> must refuse.
    let b129 = match write_file(
        &tb.root.join("sl129.json"),
        &build_subledger_json("f", "k129", 129, true),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let d129_str = tb.root.join("sl129.bin").to_string_lossy().to_string();
    let res129 = match runner.fa_book(
        &tb.book,
        &["subledger", "detail", "--input", &b129, "--out", &d129_str],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };

    // 3. Test non-folding (unbalanced) detail -> must refuse at feed with FA-REF-001 (exit 3).
    let b_bad = match write_file(
        &tb.root.join("sl_bad.json"),
        &build_subledger_json("f", "kbad", 2, false),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-04",
                "External Workpaper 128/129 rows & non-folding",
                e,
            );
        }
    };
    let d_bad_str = tb.root.join("sl_bad.bin").to_string_lossy().to_string();
    let bad_refused = (|| -> Result<(bool, String), String> {
        let det = runner.fa_book(
            &tb.book,
            &[
                "subledger",
                "detail",
                "--input",
                &b_bad,
                "--out",
                &d_bad_str,
            ],
            None,
        )?;
        if det.exit_code != 0 {
            return Ok((true, format!("detail exit {}", det.exit_code)));
        }
        let doc = runner.fa_book(
            &tb.book,
            &[
                "document",
                "add",
                &d_bad_str,
                "--kind",
                "Workpaper",
                "--mime",
                "application/vnd.franken.subledger-detail.v1",
                "--as",
                "uploader_alice",
            ],
            None,
        )?;
        let oid = doc
            .first_data()
            .and_then(|d| d.get("oid"))
            .and_then(JsonVal::as_str)
            .ok_or_else(|| "missing bad detail oid".to_string())?
            .to_string();
        let rev = runner.fa_book(
            &tb.book,
            &[
                "document",
                "attest",
                "review",
                &oid,
                "--as",
                "reviewer_jane",
            ],
            None,
        )?;
        if rev.exit_code != 0 {
            return Err(format!(
                "bad-detail attest review failed (exit {}): {}",
                rev.exit_code, rev.stderr
            ));
        }
        let dref = format!("D:{oid}");
        let feed = runner.fa_book(
            &tb.book,
            &[
                "subledger",
                "feed",
                "--document",
                &dref,
                "--date",
                "2026-03-31",
                "--key",
                "fmine1:BK-USD:extsub:NV01:bad:2026-03:g0",
            ],
            None,
        )?;
        let code = feed.refusal_code().unwrap_or("none").to_string();
        Ok((
            feed.exit_code == 3 && code == "FA-REF-001",
            format!("{code} exit {}", feed.exit_code),
        ))
    })()
    .unwrap_or((false, "error".to_string()));

    let r128_code = res128.refusal_code().unwrap_or("none").to_string();
    if res128.exit_code == 0 && feed_verified && res129.exit_code != 0 && bad_refused.0 {
        AccResult {
            id: "FA-ACC-04",
            title: "External Workpaper 128/129 rows & non-folding",
            verdict: Verdict::Pass,
            evidence: format!(
                "128-row detail accepted & verified via subledger feed/verify-feed; 129-row refused (exit {}); non-folding refused ({}).",
                res129.exit_code, bad_refused.1
            ),
            metrics: vec![("rows_128_exit".to_string(), "0".to_string())],
        }
    } else if res110.exit_code == 0
        && feed_verified
        && res128.exit_code == 3
        && r128_code == "FA-REF-192"
        && res129.exit_code == 2
        && bad_refused.0
    {
        let r112_note = if res112.exit_code == 0 {
            "112 balanced rows accepted".to_string()
        } else {
            format!(
                "112 balanced rows also refused ({r112_code} exit {})",
                res112.exit_code
            )
        };
        AccResult {
            id: "FA-ACC-04",
            title: "External Workpaper 128/129 rows & non-folding",
            verdict: Verdict::Partial,
            evidence: format!(
                "SPEC CLASH FOUND LIVE: 128-row detail refused with FA-REF-192 (exit 3, 8192-byte wire bound exceeded); {r112_note}, while 110 balanced rows ({bytes_110} B) succeeded and passed `fa subledger feed` + `verify-feed`. 129-row refused (exit 2) and non-folding detail refused ({}).",
                bad_refused.1
            ),
            metrics: vec![
                ("rows_110_bytes".to_string(), bytes_110.to_string()),
                ("rows_112_exit".to_string(), res112.exit_code.to_string()),
                ("rows_112_refusal".to_string(), r112_code),
                ("rows_128_refusal".to_string(), r128_code),
                ("rows_129_exit".to_string(), res129.exit_code.to_string()),
            ],
        }
    } else {
        fail(
            "FA-ACC-04",
            "External Workpaper 128/129 rows & non-folding",
            format!(
                "128 exit={} ({r128_code}), 110 exit={}, feed_verified={feed_verified}, 129 exit={}, bad_refused={:?}",
                res128.exit_code, res110.exit_code, res129.exit_code, bad_refused
            ),
        )
    }
}

fn run_fa_acc_05(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc05") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };

    let wp_path = match write_file(&tb.root.join("agent_wp.txt"), "agent generated calculation") {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };
    let doc = match runner.fa_book(
        &tb.book,
        &[
            "document",
            "add",
            &wp_path,
            "--kind",
            "Workpaper",
            "--mime",
            "text/plain",
            "--grade",
            "AgentUpload",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };
    let Some(wp_oid) = doc
        .first_data()
        .and_then(|d| d.get("oid"))
        .and_then(JsonVal::as_str)
        .map(ToString::to_string)
    else {
        return fail(
            "FA-ACC-05",
            "Agent profile / generated-only evidence on trunk",
            format!("AgentUpload document add failed: {}", doc.stderr),
        );
    };

    let tok_path = tb.root.join("agent.tok").to_string_lossy().to_string();
    let issued = match runner.fa_book(
        &tb.book,
        &[
            "capability",
            "issue",
            "--holder",
            "agent_bot",
            "--profile",
            "agent",
            "--op",
            "post",
            "--op",
            "read",
            "--out",
            &tok_path,
            "--as",
            "controller",
            "--grant",
            "issue_capability",
            "--grant",
            "post",
            "--grant",
            "read",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };
    if issued.exit_code != 0 {
        return fail(
            "FA-ACC-05",
            "Agent profile / generated-only evidence on trunk",
            format!(
                "capability issue failed (exit {}): {}",
                issued.exit_code, issued.stderr
            ),
        );
    }

    let intent_json = r#"{"class":"Original","effective_date":"2026-03-20","idempotency_key":"agent-trunk-1","legs":[{"side":"debit","account":"5000","amount":"10.00 USD"},{"side":"credit","account":"1000","amount":"10.00 USD"}]}"#;
    let dref = format!("D:{wp_oid}");
    let agent_post = match runner.fa_book(
        &tb.book,
        &[
            "post",
            "--intent",
            "-",
            "--evidence",
            &dref,
            "--token",
            &tok_path,
        ],
        Some(intent_json.as_bytes()),
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };
    let agent_code = agent_post.refusal_code().unwrap_or("none").to_string();

    // Also verify self-sourced unreviewed AgentUpload fails even for embedded Human operator (FA-REF-086).
    let self_post = match runner.fa_book(
        &tb.book,
        &["post", "--intent", "-", "--evidence", &dref],
        Some(intent_json.as_bytes()),
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-05",
                "Agent profile / generated-only evidence on trunk",
                e,
            );
        }
    };
    let self_code = self_post.refusal_code().unwrap_or("none").to_string();

    if agent_post.exit_code == 7
        && agent_code == "FA-REF-013"
        && self_post.exit_code == 3
        && self_code == "FA-REF-086"
    {
        AccResult {
            id: "FA-ACC-05",
            title: "Agent profile / generated-only evidence on trunk",
            verdict: Verdict::Pass,
            evidence: "Agent-profile trunk post refused fail-closed with FA-REF-013 (exit 7); unreviewed self-sourced AgentUpload evidence also refused with FA-REF-086 (exit 3).".to_string(),
            metrics: vec![
                ("agent_trunk_refusal".to_string(), agent_code),
                ("unreviewed_self_refusal".to_string(), self_code),
            ],
        }
    } else {
        fail(
            "FA-ACC-05",
            "Agent profile / generated-only evidence on trunk",
            format!(
                "agent exit={} ({agent_code}), self-sourced exit={} ({self_code})",
                agent_post.exit_code, self_post.exit_code
            ),
        )
    }
}

fn run_fa_acc_06(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc06") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };

    let close = match runner.fa_book(
        &tb.book,
        &[
            "period",
            "close",
            "FY2026-P03",
            "--reason",
            "Scheduled",
            "--yes",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    if close.exit_code != 0 {
        return fail(
            "FA-ACC-06",
            "Closed period Original refused / Adjusting approved",
            format!(
                "period close failed (exit {}): {}",
                close.exit_code, close.stderr
            ),
        );
    }

    let dref = format!("D:{}", tb.reviewed_invoice_oid);
    let orig_json = r#"{"class":"Original","effective_date":"2026-03-25","idempotency_key":"closed-orig-1","legs":[{"side":"debit","account":"5000","amount":"20.00 USD"},{"side":"credit","account":"1000","amount":"20.00 USD"}]}"#;
    let orig_path = match write_file(&tb.root.join("orig.json"), orig_json) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    let orig_res = match runner.fa_book(
        &tb.book,
        &["post", "--intent", &orig_path, "--evidence", &dref],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    let orig_code = orig_res.refusal_code().unwrap_or("none").to_string();

    // Adjusting into Closed period: sealed review -> independent approval -> post with post_closed + --yes.
    let adj_json = r#"{"class":"Adjusting","effective_date":"2026-03-31","idempotency_key":"closed-adj-1","legs":[{"side":"debit","account":"5000","amount":"20.00 USD"},{"side":"credit","account":"1000","amount":"20.00 USD"}]}"#;
    let adj_path = match write_file(&tb.root.join("adj.json"), adj_json) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    let rev_path = tb.root.join("adj.rev").to_string_lossy().to_string();
    let rev_res = match runner.fa_book(
        &tb.book,
        &[
            "post",
            "--intent",
            &adj_path,
            "--evidence",
            &dref,
            "--review-out",
            &rev_path,
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    let proposal_digest = rev_res
        .first_data()
        .and_then(|d| d.get("proposal_digest"))
        .and_then(JsonVal::as_str)
        .unwrap_or("")
        .to_string();
    let review_digest = rev_res
        .first_data()
        .and_then(|d| d.get("review_digest"))
        .and_then(JsonVal::as_str)
        .unwrap_or("")
        .to_string();

    let app_res = match runner.fa_book(
        &tb.book,
        &[
            "approve",
            "--proposal",
            &proposal_digest,
            "--as",
            "controller_bob",
            "--grant",
            "approve",
            "--grant",
            "read",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };
    let approval_vid = app_res
        .first_data()
        .and_then(|d| d.get("approval_vid"))
        .and_then(JsonVal::as_str)
        .unwrap_or("")
        .to_string();

    let adj_post = match runner.fa_book(
        &tb.book,
        &[
            "post",
            "--review",
            &rev_path,
            "--digest",
            &review_digest,
            "--approval",
            &approval_vid,
            "--grant",
            "post_closed",
            "--grant",
            "post",
            "--yes",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-06",
                "Closed period Original refused / Adjusting approved",
                e,
            );
        }
    };

    if orig_res.exit_code == 7 && orig_code == "FA-REF-010" && adj_post.exit_code == 0 {
        AccResult {
            id: "FA-ACC-06",
            title: "Closed period Original refused / Adjusting approved",
            verdict: Verdict::Pass,
            evidence: format!(
                "Original in Closed period refused with FA-REF-010 (exit 7); Adjusting sealed review approved by controller_bob ({approval_vid}) and posted with post_closed + --yes (exit 0)."
            ),
            metrics: vec![
                ("original_refusal".to_string(), orig_code),
                ("adjusting_exit".to_string(), adj_post.exit_code.to_string()),
            ],
        }
    } else {
        fail(
            "FA-ACC-06",
            "Closed period Original refused / Adjusting approved",
            format!(
                "orig exit={} ({orig_code}), adj exit={} stderr={}",
                orig_res.exit_code, adj_post.exit_code, adj_post.stderr
            ),
        )
    }
}

fn run_fa_acc_07_and_08(runner: &mut FaRunner) -> (AccResult, AccResult) {
    let tb = match setup_test_book(runner, "acc07_08") {
        Ok(b) => b,
        Err(e) => {
            return (
                fail(
                    "FA-ACC-07",
                    "Certified trial balance fa replay byte-identical",
                    e.clone(),
                ),
                fail(
                    "FA-ACC-08",
                    "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)",
                    e,
                ),
            );
        }
    };

    // Post one reviewed summary entry so TB is non-trivial.
    let dref = format!("D:{}", tb.reviewed_invoice_oid);
    let entry_path = match write_file(
        &tb.root.join("entry.json"),
        r#"{"class":"Original","effective_date":"2026-03-15","idempotency_key":"fmine1:BK-USD:ore:2026-03:g0","legs":[{"side":"debit","account":"1200","amount":"1250.00 USD"},{"side":"credit","account":"1000","amount":"1250.00 USD"}]}"#,
    ) {
        Ok(p) => p,
        Err(e) => {
            return (
                fail(
                    "FA-ACC-07",
                    "Certified trial balance fa replay byte-identical",
                    e.clone(),
                ),
                fail(
                    "FA-ACC-08",
                    "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)",
                    e,
                ),
            );
        }
    };
    let post = match runner.fa_book(
        &tb.book,
        &["post", "--intent", &entry_path, "--evidence", &dref],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return (
                fail(
                    "FA-ACC-07",
                    "Certified trial balance fa replay byte-identical",
                    e.clone(),
                ),
                fail(
                    "FA-ACC-08",
                    "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)",
                    e,
                ),
            );
        }
    };
    if post.exit_code != 0 {
        let msg = format!(
            "seed post failed (exit {}): {}",
            post.exit_code, post.stderr
        );
        return (
            fail(
                "FA-ACC-07",
                "Certified trial balance fa replay byte-identical",
                msg.clone(),
            ),
            fail(
                "FA-ACC-08",
                "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)",
                msg,
            ),
        );
    }

    // FA-ACC-07: certify TB and replay twice -> byte-identical.
    let cert_str = tb.root.join("tb.cert").to_string_lossy().to_string();
    let r1_path = tb.root.join("replay1.bin");
    let r2_path = tb.root.join("replay2.bin");
    let r1_str = r1_path.to_string_lossy().to_string();
    let r2_str = r2_path.to_string_lossy().to_string();

    let tb_res = runner.fa_book(
        &tb.book,
        &[
            "tb",
            "--period",
            "FY2026-P03",
            "--certify",
            "--certificate-out",
            &cert_str,
        ],
        None,
    );
    let rep1 = runner.fa_book(&tb.book, &["replay", &cert_str, "--output", &r1_str], None);
    let rep2 = runner.fa_book(&tb.book, &["replay", &cert_str, "--output", &r2_str], None);

    let r07 = match (tb_res, rep1, rep2) {
        (Ok(t), Ok(a), Ok(b)) if t.exit_code == 0 && a.exit_code == 0 && b.exit_code == 0 => {
            let b1 = fs::read(&r1_path).unwrap_or_default();
            let b2 = fs::read(&r2_path).unwrap_or_default();
            if !b1.is_empty() && b1 == b2 {
                AccResult {
                    id: "FA-ACC-07",
                    title: "Certified trial balance fa replay byte-identical",
                    verdict: Verdict::Pass,
                    evidence: format!(
                        "Certified FY2026-P03 trial balance replayed twice to exact byte-identical output ({} bytes).",
                        b1.len()
                    ),
                    metrics: vec![("replay_bytes".to_string(), b1.len().to_string())],
                }
            } else {
                fail(
                    "FA-ACC-07",
                    "Certified trial balance fa replay byte-identical",
                    format!(
                        "replay byte mismatch or empty (len1={}, len2={})",
                        b1.len(),
                        b2.len()
                    ),
                )
            }
        }
        (t, a, b) => fail(
            "FA-ACC-07",
            "Certified trial balance fa replay byte-identical",
            format!(
                "tb={:?}, replay1={:?}, replay2={:?}",
                t.map(|r| r.exit_code),
                a.map(|r| r.exit_code),
                b.map(|r| r.exit_code)
            ),
        ),
    };

    // FA-ACC-08: checkpoint -> bundle produce -> fa-verify (exit 0) -> 1-byte tamper -> exit 8.
    let r08 = (|| -> Result<AccResult, String> {
        let cp = runner.fa_book(&tb.book, &["checkpoint", "create", "--grant", "witness"], None)?;
        if cp.exit_code != 0 {
            return Err(format!("checkpoint create failed (exit {}): {}", cp.exit_code, cp.stderr));
        }
        let fab_path = tb.root.join("book.fab");
        let rcpt_path = tb.root.join("book.receipt");
        let fab_str = fab_path.to_string_lossy().to_string();
        let rcpt_str = rcpt_path.to_string_lossy().to_string();
        let prod = runner.fa_book(
            &tb.book,
            &["bundle", "produce", "--out", &fab_str, "--receipt-out", &rcpt_str],
            None,
        )?;
        if prod.exit_code != 0 {
            return Err(format!("bundle produce failed (exit {}): {}", prod.exit_code, prod.stderr));
        }
        let pk = prod
            .first_data()
            .and_then(|d| d.get("checkpoint_public_key"))
            .and_then(JsonVal::as_str)
            .ok_or_else(|| "missing checkpoint_public_key".to_string())?
            .to_string();

        let v_clean = runner.fa_verify(&["bundle", &fab_str, "--key", &pk, "--receipt", &rcpt_str, "--json"])?;
        let clean_verdict = v_clean
            .events
            .first()
            .and_then(|e| e.get("verdict"))
            .and_then(JsonVal::as_str)
            .unwrap_or("");

        let mut bytes = fs::read(&fab_path).map_err(|e| format!("read fab: {e}"))?;
        if bytes.is_empty() {
            return Err("produced .fab bundle is empty".to_string());
        }
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0x01;
        let tamp_path = tb.root.join("book_tampered.fab");
        fs::write(&tamp_path, &bytes).map_err(|e| format!("write tampered fab: {e}"))?;
        let tamp_str = tamp_path.to_string_lossy().to_string();

        let v_tamp = runner.fa_verify(&["bundle", &tamp_str, "--key", &pk, "--receipt", &rcpt_str, "--json"])?;
        let tamp_verdict = v_tamp
            .events
            .first()
            .and_then(|e| e.get("verdict"))
            .and_then(JsonVal::as_str)
            .unwrap_or("");

        if v_clean.exit_code == 0
            && clean_verdict == "verified"
            && v_tamp.exit_code == 8
            && tamp_verdict == "failed"
        {
            Ok(AccResult {
                id: "FA-ACC-08",
                title: "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)",
                verdict: Verdict::Pass,
                evidence: format!(
                    "Clean bundle ({} B) verified offline (exit 0, verdict=verified); single-bit tamper at offset {mid} refused (exit 8, verdict=failed).",
                    bytes.len()
                ),
                metrics: vec![
                    ("bundle_bytes".to_string(), bytes.len().to_string()),
                    ("clean_exit".to_string(), "0".to_string()),
                    ("tamper_exit".to_string(), "8".to_string()),
                ],
            })
        } else {
            Err(format!(
                "clean=(exit {}, {clean_verdict}), tampered=(exit {}, {tamp_verdict})",
                v_clean.exit_code, v_tamp.exit_code
            ))
        }
    })()
    .unwrap_or_else(|e| fail("FA-ACC-08", "fa bundle produce -> fa-verify (exit 0) & tamper (exit 8)", e));

    (r07, r08)
}

fn run_fa_acc_09(runner: &mut FaRunner, cfg: &SuiteConfig) -> AccResult {
    let full_scale =
        cfg.scale_entries >= 100_000 && cfg.scale_summaries >= 300 && cfg.release_verified;
    let total_posts = if full_scale {
        cfg.scale_summaries
    } else {
        cfg.scale_probe
    };
    if total_posts == 0 {
        return AccResult {
            id: "FA-ACC-09",
            title: "Scale: release 10^5 entries, 300 summaries (p99 <= 2s, slope <= 0.02 ms/entry)",
            verdict: Verdict::PendingReleaseScale,
            evidence: "Not run at 10^5-entry release scale (requires release `fa`/`fad` binaries and `--scale-entries 100000 --scale-summaries 300 --release-verified`).".to_string(),
            metrics: vec![],
        };
    }

    let tb = match setup_test_book(runner, "acc09") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-09",
                "Scale: release 10^5 entries, 300 summaries (p99 <= 2s, slope <= 0.02 ms/entry)",
                e,
            );
        }
    };
    let fad = match FadGuard::spawn(&runner.bins.fad, &tb.book, &tb.root) {
        Ok(g) => g,
        Err(e) => {
            return fail(
                "FA-ACC-09",
                "Scale: release 10^5 entries, 300 summaries (p99 <= 2s, slope <= 0.02 ms/entry)",
                e,
            );
        }
    };

    // Optional seed phase (in batches of 50) if scale_entries > 0.
    let dref = format!("D:{}", tb.reviewed_invoice_oid);
    let mut seeded = 0usize;
    if full_scale {
        let mut batch_idx = 0usize;
        while seeded < cfg.scale_entries {
            let chunk = (cfg.scale_entries - seeded).min(50);
            let mut intents = Vec::with_capacity(chunk);
            for j in 0..chunk {
                let id = seeded + j;
                intents.push(format!(
                    r#"{{"class":"Original","effective_date":"2026-03-10","idempotency_key":"seed-{id}","evidence":["{dref}"],"legs":[{{"side":"debit","account":"5000","amount":"1.00 USD"}},{{"side":"credit","account":"1000","amount":"1.00 USD"}}]}}"#
                ));
            }
            let body = format!(
                r#"{{"idempotency_key":"seed-batch-{batch_idx}","intents":[{}]}}"#,
                intents.join(",")
            );
            let p = match write_file(&tb.root.join("seed_batch.json"), &body) {
                Ok(p) => p,
                Err(e) => {
                    fad.stop();
                    return fail("FA-ACC-09", "Scale benchmark", e);
                }
            };
            match runner.fa_book(&tb.book, &["post", "--intent", &p, "--via", "fad"], None) {
                Ok(res) if res.exit_code == 0 => {}
                Ok(res) => {
                    fad.stop();
                    return fail(
                        "FA-ACC-09",
                        "Scale benchmark",
                        format!(
                            "seed batch {batch_idx} failed (exit {}): {}",
                            res.exit_code, res.stderr
                        ),
                    );
                }
                Err(e) => {
                    fad.stop();
                    return fail("FA-ACC-09", "Scale benchmark", e);
                }
            }
            seeded += chunk;
            batch_idx += 1;
        }
    }

    let mut samples: Vec<(f64, f64)> = Vec::with_capacity(total_posts);
    for i in 0..total_posts {
        let intent = format!(
            r#"{{"class":"Original","effective_date":"2026-03-20","idempotency_key":"scale-sum-{i}","evidence":["{dref}"],"legs":[{{"side":"debit","account":"1200","amount":"10.00 USD"}},{{"side":"credit","account":"1000","amount":"10.00 USD"}}]}}"#
        );
        let p = match write_file(&tb.root.join("scale_one.json"), &intent) {
            Ok(p) => p,
            Err(e) => {
                fad.stop();
                return fail("FA-ACC-09", "Scale benchmark", e);
            }
        };
        let res = match runner.fa_book(&tb.book, &["post", "--intent", &p, "--via", "fad"], None) {
            Ok(r) => r,
            Err(e) => {
                fad.stop();
                return fail("FA-ACC-09", "Scale benchmark", e);
            }
        };
        if res.exit_code != 0 {
            fad.stop();
            return fail(
                "FA-ACC-09",
                "Scale benchmark",
                format!(
                    "summary post {i} failed (exit {}): {}",
                    res.exit_code, res.stderr
                ),
            );
        }
        samples.push(((seeded + i) as f64, res.elapsed_ms));
    }
    fad.stop();

    let latencies: Vec<f64> = samples.iter().map(|&(_, ms)| ms).collect();
    let p50 = percentile_ms(&latencies, 0.50);
    let p99 = percentile_ms(&latencies, 0.99);
    let slope = linear_regression_slope_ms_per_entry(&samples);

    let (verdict, detail) = if full_scale {
        if p99 <= 2_000.0 && slope <= 0.02 {
            (
                Verdict::Pass,
                format!(
                    "Release scale PASS at {seeded} seeded entries + {total_posts} summaries via fad: p50={p50:.1} ms, p99={p99:.1} ms (<= 2000), slope={slope:.5} ms/entry (<= 0.02)."
                ),
            )
        } else {
            (
                Verdict::Fail,
                format!(
                    "Release scale FAIL at {seeded} seeded entries + {total_posts} summaries via fad: p50={p50:.1} ms, p99={p99:.1} ms (target <= 2000), slope={slope:.5} ms/entry (target <= 0.02)."
                ),
            )
        }
    } else {
        (
            Verdict::PendingReleaseScale,
            format!(
                "Small probe only ({total_posts} posts via fad, {seeded} seeded entries; NOT release 10^5 scale): p50={p50:.1} ms, p99={p99:.1} ms, slope={slope:.4} ms/entry. Full 10^5-entry release benchmark remains PENDING."
            ),
        )
    };

    AccResult {
        id: "FA-ACC-09",
        title: "Scale: release 10^5 entries, 300 summaries (p99 <= 2s, slope <= 0.02 ms/entry)",
        verdict,
        evidence: detail,
        metrics: vec![
            ("seeded_entries".to_string(), seeded.to_string()),
            ("measured_posts".to_string(), total_posts.to_string()),
            ("p50_ms".to_string(), format!("{p50:.2}")),
            ("p99_ms".to_string(), format!("{p99:.2}")),
            ("slope_ms_per_entry".to_string(), format!("{slope:.5}")),
        ],
    }
}

fn run_fa_acc_10(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc10") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-10",
                "Unbalanced metal/commodity leg -> FA-REF-001",
                e,
            );
        }
    };

    // Probe whether upstream FD-FA-01 (`XAU_OZ`) has landed yet.
    let xau_chart = match write_file(
        &tb.root.join("chart_xau.json"),
        r#"{"accounts":[{"code":"1220","name":"Gold Dore","type":"Asset","leaf":true,"unit":"XAU_OZ"}]}"#,
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-10",
                "Unbalanced metal/commodity leg -> FA-REF-001",
                e,
            );
        }
    };
    let xau_import = match runner.fa_book(&tb.book, &["chart", "import", &xau_chart], None) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-10",
                "Unbalanced metal/commodity leg -> FA-REF-001",
                e,
            );
        }
    };

    let dref = format!("D:{}", tb.reviewed_invoice_oid);
    if xau_import.exit_code == 0 {
        let unbal = match write_file(
            &tb.root.join("unbal_xau.json"),
            r#"{"class":"Original","effective_date":"2026-03-15","idempotency_key":"unbal-xau-1","legs":[{"side":"debit","account":"1220","amount":"10.000 XAU_OZ"},{"side":"credit","account":"1220","amount":"9.500 XAU_OZ"}]}"#,
        ) {
            Ok(p) => p,
            Err(e) => {
                return fail(
                    "FA-ACC-10",
                    "Unbalanced metal/commodity leg -> FA-REF-001",
                    e,
                );
            }
        };
        let res = match runner.fa_book(
            &tb.book,
            &["post", "--intent", &unbal, "--evidence", &dref],
            None,
        ) {
            Ok(r) => r,
            Err(e) => {
                return fail(
                    "FA-ACC-10",
                    "Unbalanced metal/commodity leg -> FA-REF-001",
                    e,
                );
            }
        };
        let code = res.refusal_code().unwrap_or("none").to_string();
        if res.exit_code == 3 && code == "FA-REF-001" {
            return AccResult {
                id: "FA-ACC-10",
                title: "Unbalanced metal/commodity leg -> FA-REF-001",
                verdict: Verdict::Pass,
                evidence: "XAU_OZ unit registered; unbalanced XAU_OZ leg refused with FA-REF-001 (exit 3).".to_string(),
                metrics: vec![("unit_tested".to_string(), "XAU_OZ".to_string())],
            };
        }
        return fail(
            "FA-ACC-10",
            "Unbalanced metal/commodity leg -> FA-REF-001",
            format!(
                "XAU_OZ unbalanced post returned exit {} ({code})",
                res.exit_code
            ),
        );
    }

    // XAU_OZ not yet registered (FD-FA-01 pending): verify per-unit balance law on non-fiat `BTC` proxy.
    let unbal_btc = match write_file(
        &tb.root.join("unbal_btc.json"),
        r#"{"class":"Original","effective_date":"2026-03-15","idempotency_key":"unbal-btc-1","legs":[{"side":"debit","account":"1210","amount":"1.50000000 BTC"},{"side":"credit","account":"1210","amount":"1.00000000 BTC"}]}"#,
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-10",
                "Unbalanced metal/commodity leg -> FA-REF-001",
                e,
            );
        }
    };
    let res = match runner.fa_book(
        &tb.book,
        &["post", "--intent", &unbal_btc, "--evidence", &dref],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-10",
                "Unbalanced metal/commodity leg -> FA-REF-001",
                e,
            );
        }
    };
    let code = res.refusal_code().unwrap_or("none").to_string();
    if res.exit_code == 3 && code == "FA-REF-001" {
        AccResult {
            id: "FA-ACC-10",
            title: "Unbalanced metal/commodity leg -> FA-REF-001",
            verdict: Verdict::PendingUpstream,
            evidence: format!(
                "XAU_OZ rejected at chart import (exit {}, FD-FA-01 still pending; FA ships 13 units without XAU_OZ/CU_LB). Non-fiat BTC proxy unbalanced leg verified FA-REF-001 (exit 3); interim posture §21.3.6 money-only legs active.",
                xau_import.exit_code
            ),
            metrics: vec![
                (
                    "xau_oz_import_exit".to_string(),
                    xau_import.exit_code.to_string(),
                ),
                ("btc_proxy_refusal".to_string(), code),
            ],
        }
    } else {
        fail(
            "FA-ACC-10",
            "Unbalanced metal/commodity leg -> FA-REF-001",
            format!("BTC proxy returned exit {} ({code})", res.exit_code),
        )
    }
}

fn run_fa_acc_11(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc11") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-11",
                "Second fad on same book -> FA-REF-018 exit 6",
                e,
            );
        }
    };
    let fad = match FadGuard::spawn(&runner.bins.fad, &tb.book, &tb.root) {
        Ok(g) => g,
        Err(e) => {
            return fail(
                "FA-ACC-11",
                "Second fad on same book -> FA-REF-018 exit 6",
                e,
            );
        }
    };

    let book_str = tb.book.to_string_lossy().to_string();
    let root_str = tb.root.to_string_lossy().to_string();
    let second = runner.fad_raw(&[
        "serve",
        "--book",
        &book_str,
        "--files-root",
        &root_str,
        "--json",
    ]);
    fad.stop();

    match second {
        Ok(res) => {
            let code = res.refusal_code().unwrap_or("none").to_string();
            if res.exit_code == 6 && code == "FA-REF-018" {
                AccResult {
                    id: "FA-ACC-11",
                    title: "Second fad on same book -> FA-REF-018 exit 6",
                    verdict: Verdict::Pass,
                    evidence: "Second `fad serve` on leased book refused fail-closed with FA-REF-018 (exit 6); primary writer lease remained intact.".to_string(),
                    metrics: vec![("refusal_code".to_string(), code)],
                }
            } else {
                fail(
                    "FA-ACC-11",
                    "Second fad on same book -> FA-REF-018 exit 6",
                    format!(
                        "expected FA-REF-018 exit 6, got exit {} ({code}): {}",
                        res.exit_code, res.stderr
                    ),
                )
            }
        }
        Err(e) => fail(
            "FA-ACC-11",
            "Second fad on same book -> FA-REF-018 exit 6",
            e,
        ),
    }
}

fn run_fa_acc_12(runner: &mut FaRunner, cfg: &SuiteConfig) -> AccResult {
    let seeds = cfg.crash_seeds.max(1);
    let tb = match setup_test_book(runner, "acc12") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-12",
                "Kill fad between dry-run and commit -> replan, no dup",
                e,
            );
        }
    };
    let dref = format!("D:{}", tb.reviewed_invoice_oid);

    for seed in 0..seeds {
        let fad1 = match FadGuard::spawn(&runner.bins.fad, &tb.book, &tb.root) {
            Ok(g) => g,
            Err(e) => {
                return fail(
                    "FA-ACC-12",
                    "Kill fad between dry-run and commit -> replan, no dup",
                    format!("seed {seed} spawn fad1: {e}"),
                );
            }
        };

        let e_a = format!(
            r#"{{"class":"Original","effective_date":"2026-03-26","idempotency_key":"crash-a-{seed}","evidence":["{dref}"],"legs":[{{"side":"debit","account":"5000","amount":"15.00 USD"}},{{"side":"credit","account":"1000","amount":"15.00 USD"}}]}}"#
        );
        let e_a_path = match write_file(&tb.root.join(format!("e_a_{seed}.json")), &e_a) {
            Ok(p) => p,
            Err(e) => return fail("FA-ACC-12", "Kill fad between dry-run and commit", e),
        };
        let plan_path = tb
            .root
            .join(format!("e_a_{seed}.plan"))
            .to_string_lossy()
            .to_string();

        let dry = match runner.fa_book(
            &tb.book,
            &[
                "post",
                "--intent",
                &e_a_path,
                "--dry-run",
                "--plan-out",
                &plan_path,
                "--via",
                "fad",
            ],
            None,
        ) {
            Ok(r) => r,
            Err(e) => return fail("FA-ACC-12", "Kill fad between dry-run and commit", e),
        };
        if dry.exit_code != 0 {
            return fail(
                "FA-ACC-12",
                "Kill fad between dry-run and commit",
                format!(
                    "seed {seed} dry-run failed (exit {}): {}",
                    dry.exit_code, dry.stderr
                ),
            );
        }

        // SIGKILL fad between dry-run and commit!
        if let Err(e) = fad1.hard_kill() {
            return fail("FA-ACC-12", "Kill fad between dry-run and commit", e);
        }

        // Restart fad, post intervening entry B so saved plan's basis is stale.
        let fad2 = match FadGuard::spawn(&runner.bins.fad, &tb.book, &tb.root) {
            Ok(g) => g,
            Err(e) => {
                return fail(
                    "FA-ACC-12",
                    "Kill fad between dry-run and commit",
                    format!("seed {seed} restart fad2 after SIGKILL: {e}"),
                );
            }
        };

        let e_b = format!(
            r#"{{"class":"Original","effective_date":"2026-03-26","idempotency_key":"crash-b-{seed}","evidence":["{dref}"],"legs":[{{"side":"debit","account":"5000","amount":"5.00 USD"}},{{"side":"credit","account":"1000","amount":"5.00 USD"}}]}}"#
        );
        let e_b_path = match write_file(&tb.root.join(format!("e_b_{seed}.json")), &e_b) {
            Ok(p) => p,
            Err(e) => return fail("FA-ACC-12", "Kill fad between dry-run and commit", e),
        };
        let post_b = match runner.fa_book(
            &tb.book,
            &["post", "--intent", &e_b_path, "--via", "fad"],
            None,
        ) {
            Ok(r) => r,
            Err(e) => return fail("FA-ACC-12", "Kill fad between dry-run and commit", e),
        };
        if post_b.exit_code != 0 {
            return fail(
                "FA-ACC-12",
                "Kill fad between dry-run and commit",
                format!(
                    "seed {seed} intervening post failed (exit {}): {}",
                    post_b.exit_code, post_b.stderr
                ),
            );
        }

        // Committing the pre-crash plan must refuse with FA-REF-034 (exit 6) and return fresh_plan.bytes.
        let stale = match runner.fa_book(
            &tb.book,
            &["commit", "--plan", &plan_path, "--via", "fad"],
            None,
        ) {
            Ok(r) => r,
            Err(e) => return fail("FA-ACC-12", "Kill fad between dry-run and commit", e),
        };
        let stale_code = stale.refusal_code().unwrap_or("none").to_string();
        let fresh_plan = stale
            .first_data()
            .and_then(|d| d.get("detail"))
            .and_then(|d| d.get("fresh_plan"));
        let Some(fresh_plan) =
            fresh_plan.filter(|_| stale.exit_code == 6 && stale_code == "FA-REF-034")
        else {
            return fail(
                "FA-ACC-12",
                "Kill fad between dry-run and commit",
                format!(
                    "seed {seed} stale commit expected FA-REF-034 exit 6 with fresh_plan, got exit {} ({stale_code})",
                    stale.exit_code
                ),
            );
        };
        if let Err(e) = check_publication_after_crash(runner, &tb, fad2, fresh_plan) {
            return fail(
                "FA-ACC-12",
                "Kill fad before and after commit -> one publication",
                format!("seed {seed}: {e}"),
            );
        }
    }

    let verdict = if seeds >= 1_000 {
        Verdict::Pass
    } else {
        Verdict::Partial
    };
    let mut evidence = format!(
        "{seeds}/{seeds} live two-crash cycles passed. FA refused the stale plan with FA-REF-034 (exit 6). Post-publication recovery found the entry and the exact replay returned the original receipt at the same trunk head (0 duplicates)."
    );
    if verdict == Verdict::Partial {
        evidence.push_str(" The full campaign requires 1,000 seeds.");
    }
    AccResult {
        id: "FA-ACC-12",
        title: "Kill fad before and after commit -> one publication",
        verdict,
        evidence,
        metrics: vec![("live_sigkill_cycles".to_string(), seeds.to_string())],
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CommitPublication<'a> {
    book: &'a str,
    vid: &'a str,
    entry_digest: &'a str,
    plan_digest: &'a str,
    certificate_digest: &'a str,
    recorded_at: i64,
    head: i64,
}

fn commit_publication(reply: &CmdResult, replay: bool) -> Option<CommitPublication<'_>> {
    let [event] = reply.events.as_slice() else {
        return None;
    };
    let data = event.get("data")?;
    let coordinate = event.get("coordinate")?;
    let period = data.get("period")?;
    let expected_period = if replay {
        matches!(period, JsonVal::Null)
    } else {
        period.as_str() == Some("FY2026-P03")
    };
    if reply.exit_code != 0
        || event.get("event")?.as_str()? != "plan_committed"
        || coordinate.get("branch")?.as_str()? != "trunk"
        || data.get("already_recorded")?.as_bool()? != replay
        || !expected_period
    {
        return None;
    }
    let head = coordinate.get("known_at")?.as_i64()?;
    let recorded_at = data.get("recorded_at")?.as_i64()?;
    if recorded_at <= 0 || recorded_at > head {
        return None;
    }
    let valid_hex = |value: &str, digits| {
        value.len() == digits
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    let book = event.get("book")?.as_str()?;
    let vid = data.get("vid")?.as_str()?;
    let entry_digest = data.get("entry_digest")?.as_str()?;
    let plan_digest = data.get("plan_digest")?.as_str()?;
    let certificate_digest = data.get("certificate_digest")?.as_str()?;
    if !valid_hex(book, 32)
        || !valid_hex(vid, 32)
        || ![entry_digest, plan_digest, certificate_digest]
            .into_iter()
            .all(|value| valid_hex(value, 64))
    {
        return None;
    }
    Some(CommitPublication {
        book,
        vid,
        entry_digest,
        plan_digest,
        certificate_digest,
        recorded_at,
        head,
    })
}

fn check_publication_after_crash(
    runner: &mut FaRunner,
    tb: &TestBook,
    fad: FadGuard,
    fresh_plan: &JsonVal,
) -> Result<(), String> {
    let bytes = fresh_plan
        .get("bytes")
        .and_then(JsonVal::as_str)
        .filter(|bytes| !bytes.is_empty())
        .ok_or("FA did not return fresh plan bytes")?;
    let args = ["commit", "--plan", "-", "--via", "fad"];
    let first = runner.fa_book(&tb.book, &args, Some(bytes.as_bytes()))?;
    let publication = commit_publication(&first, false).ok_or_else(|| {
        format!(
            "invalid first commit acknowledgement (exit {}): {}",
            first.exit_code, first.stderr
        )
    })?;
    if fresh_plan.get("plan_digest").and_then(JsonVal::as_str) != Some(publication.plan_digest)
        || fresh_plan
            .get("certificate_digest")
            .and_then(JsonVal::as_str)
            != Some(publication.certificate_digest)
        || !fresh_plan
            .get("snapshot_seq")
            .and_then(JsonVal::as_i64)
            .is_some_and(|seq| seq < publication.recorded_at)
    {
        return Err(
            "first commit receipt disagrees with the fresh plan identity or snapshot".into(),
        );
    }

    // Keep the first acknowledgement as the oracle, then crash before doing any
    // reconciliation or retry. The recovery request uses the same sealed bytes.
    fad.hard_kill()?;
    let reopened = FadGuard::spawn(&runner.bins.fad, &tb.book, &tb.root)?;
    let lookup = runner.fa_book(
        &tb.book,
        &["entry", "show", publication.vid, "--via", "fad"],
        None,
    )?;
    let [event] = lookup.events.as_slice() else {
        return Err(format!(
            "unexpected entry lookup envelope count (exit {})",
            lookup.exit_code
        ));
    };
    let data = event.get("data").ok_or("entry lookup has no data")?;
    let coordinate = event
        .get("coordinate")
        .ok_or("entry lookup has no coordinate")?;
    if lookup.exit_code != 0
        || event.get("event").and_then(JsonVal::as_str) != Some("entry")
        || event.get("book").and_then(JsonVal::as_str) != Some(publication.book)
        || coordinate.get("branch").and_then(JsonVal::as_str) != Some("trunk")
        || coordinate.get("known_at").and_then(JsonVal::as_i64) != Some(publication.head)
        || data.get("found").and_then(JsonVal::as_bool) != Some(true)
        || data.get("vid").and_then(JsonVal::as_str) != Some(publication.vid)
        || data.get("entry_digest").and_then(JsonVal::as_str) != Some(publication.entry_digest)
        || data.get("recorded_at").and_then(JsonVal::as_i64) != Some(publication.recorded_at)
    {
        return Err(format!(
            "reopened ledger disagrees with the publication (lookup exit {})",
            lookup.exit_code
        ));
    }
    let replay = runner.fa_book(&tb.book, &args, Some(bytes.as_bytes()))?;
    if commit_publication(&replay, true).as_ref() != Some(&publication) {
        return Err(format!(
            "replay changed or lost the original publication (exit {}): {}",
            replay.exit_code, replay.stderr
        ));
    }
    reopened.stop();
    Ok(())
}

fn run_fa_acc_13(runner: &mut FaRunner) -> AccResult {
    let tb = match setup_test_book(runner, "acc13") {
        Ok(b) => b,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };

    // Prepare reviewed external subledger detail Workpaper.
    let sl_path = match write_file(
        &tb.root.join("sl13.json"),
        &build_subledger_json("fmine-ore", "NV01:13", 2, true),
    ) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let sl_bin = tb.root.join("sl13.bin").to_string_lossy().to_string();
    let det = match runner.fa_book(
        &tb.book,
        &["subledger", "detail", "--input", &sl_path, "--out", &sl_bin],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    if det.exit_code != 0 {
        return fail(
            "FA-ACC-13",
            "PostBatch with external-subledger summaries (OPEN-B4-03)",
            det.stderr,
        );
    }
    let sl_doc = match runner.fa_book(
        &tb.book,
        &[
            "document",
            "add",
            &sl_bin,
            "--kind",
            "Workpaper",
            "--mime",
            "application/vnd.franken.subledger-detail.v1",
            "--as",
            "uploader_alice",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let Some(sl_oid) = sl_doc
        .first_data()
        .and_then(|d| d.get("oid"))
        .and_then(JsonVal::as_str)
        .map(ToString::to_string)
    else {
        return fail(
            "FA-ACC-13",
            "PostBatch with external-subledger summaries (OPEN-B4-03)",
            "missing sl_oid".to_string(),
        );
    };
    let sl_rev = match runner.fa_book(
        &tb.book,
        &[
            "document",
            "attest",
            "review",
            &sl_oid,
            "--as",
            "reviewer_jane",
        ],
        None,
    ) {
        Ok(r) if r.exit_code == 0 => r,
        Ok(r) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                format!("attest review failed (exit {}): {}", r.exit_code, r.stderr),
            );
        }
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let _ = sl_rev;

    // 1. Attempt PostBatch member citing the reviewed detail Workpaper, then verify-feed on it.
    let batch_json = format!(
        r#"{{
            "idempotency_key": "fmine1:BK-USD:batch-ext13:g0",
            "intents": [
                {{"class":"Original","effective_date":"2026-03-31","idempotency_key":"fmine1:BK-USD:ext13:m0",
                  "evidence":["D:{sl_oid}","D:{inv_oid}"],
                  "legs":[{{"side":"debit","account":"1200","amount":"10.00 USD"}},{{"side":"credit","account":"1000","amount":"10.00 USD"}}]}}
            ]
        }}"#,
        inv_oid = tb.reviewed_invoice_oid
    );
    let b_path = match write_file(&tb.root.join("b13.json"), &batch_json) {
        Ok(p) => p,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let b_res = match runner.fa_book(&tb.book, &["post", "--intent", &b_path], None) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let batch_m0_vid = extract_member_vids(b_res.first_data())
        .into_iter()
        .next()
        .map(|(v, _)| v)
        .unwrap_or_default();

    let vf_batch = if !batch_m0_vid.is_empty() {
        runner
            .fa_book(&tb.book, &["subledger", "verify-feed", &batch_m0_vid], None)
            .ok()
    } else {
        None
    };

    if let Some(vf) = &vf_batch
        && vf.exit_code == 0
    {
        return AccResult {
            id: "FA-ACC-13",
            title: "PostBatch with external-subledger summaries (OPEN-B4-03)",
            verdict: Verdict::Pass,
            evidence: format!(
                "PostBatch member {batch_m0_vid} accepted natively as external subledger summary and passed `fa subledger verify-feed`."
            ),
            metrics: vec![(
                "open_b4_03_resolution".to_string(),
                "native_batch".to_string(),
            )],
        };
    }

    // 2. Verify the per-entry `fa subledger feed` path succeeds and passes `fa subledger verify-feed`.
    let dref = format!("D:{sl_oid}");
    let per_entry = match runner.fa_book(
        &tb.book,
        &[
            "subledger",
            "feed",
            "--document",
            &dref,
            "--date",
            "2026-03-31",
            "--key",
            "fmine1:BK-USD:extsub:NV01:13:g0",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => {
            return fail(
                "FA-ACC-13",
                "PostBatch with external-subledger summaries (OPEN-B4-03)",
                e,
            );
        }
    };
    let feed_vid = per_entry
        .first_data()
        .and_then(|d| d.get("vid"))
        .and_then(JsonVal::as_str)
        .unwrap_or("")
        .to_string();
    let vf_per_entry = if !feed_vid.is_empty() {
        runner
            .fa_book(&tb.book, &["subledger", "verify-feed", &feed_vid], None)
            .ok()
    } else {
        None
    };

    let batch_vf_code = vf_batch
        .as_ref()
        .and_then(|r| r.refusal_code())
        .unwrap_or("none")
        .to_string();

    if per_entry.exit_code == 0
        && vf_per_entry.as_ref().is_some_and(|r| r.exit_code == 0)
        && vf_batch
            .as_ref()
            .is_some_and(|r| r.exit_code == 3 && batch_vf_code == "FA-REF-192")
    {
        AccResult {
            id: "FA-ACC-13",
            title: "PostBatch with external-subledger summaries (OPEN-B4-03)",
            verdict: Verdict::Pass,
            evidence: format!(
                "OPEN-B4-03 RESOLVED TO PER-ENTRY POSTING: PostBatch posts ordinary Original member ({batch_m0_vid}) citing the Workpaper, but `fa subledger verify-feed` refuses it with FA-REF-192 (exit 3: not an external subledger summary). Per-entry `fa subledger feed` ({feed_vid}) passes `fa subledger verify-feed` (exit 0); FD-FA-15 fallback documented."
            ),
            metrics: vec![
                (
                    "open_b4_03_resolution".to_string(),
                    "per_entry_subledger_feed".to_string(),
                ),
                ("batch_verify_feed_refusal".to_string(), batch_vf_code),
            ],
        }
    } else {
        fail(
            "FA-ACC-13",
            "PostBatch with external-subledger summaries (OPEN-B4-03)",
            format!(
                "batch_exit={}, vf_batch={:?}, per_entry_exit={}, vf_per_entry={:?}",
                b_res.exit_code,
                vf_batch.map(|r| r.exit_code),
                per_entry.exit_code,
                vf_per_entry.map(|r| r.exit_code)
            ),
        )
    }
}

/// `FA-ACC-14` (`ADR-ERP-MIRROR-01`, plan §21.3.7, `bd-l7mc.3`): `fa assert-balance` records a
/// `RegisterEquals` attestation for exact debit and credit balances, and refuses both `+1` and
/// `-1` minor unit perturbations with `FA-REF-140` (exit 3), writing nothing (both `known_at` and
/// the read-only trial-balance fold bytes remain unchanged).
fn run_fa_acc_14(runner: &mut FaRunner) -> AccResult {
    let title = "fa assert-balance exact and +-1 minor unit (FA-REF-140)";
    let tb = match setup_test_book(runner, "acc14") {
        Ok(b) => b,
        Err(e) => return fail("FA-ACC-14", title, e),
    };

    let intent_json = format!(
        r#"{{"class":"Original","effective_date":"2026-03-20","idempotency_key":"fmine1:BK-USD:acc14:g0","evidence":["D:{oid}"],"legs":[{{"side":"debit","account":"1200","amount":"1500.00 USD"}},{{"side":"credit","account":"1000","amount":"1500.00 USD"}}]}}"#,
        oid = tb.reviewed_invoice_oid
    );
    let intent_path = match write_file(&tb.root.join("acc14_intent.json"), &intent_json) {
        Ok(p) => p,
        Err(e) => return fail("FA-ACC-14", title, e),
    };
    let post = match runner.fa_book(&tb.book, &["post", "--intent", &intent_path], None) {
        Ok(r) => r,
        Err(e) => return fail("FA-ACC-14", title, e),
    };
    if post.exit_code != 0 {
        return fail(
            "FA-ACC-14",
            title,
            format!(
                "setup post failed (exit {}): {}",
                post.exit_code, post.stderr
            ),
        );
    }

    // 1. Exact assertions on both debit (+1500.00 USD on 1200) and credit (-1500.00 USD on 1000).
    let exact_dr = match runner.fa_book(
        &tb.book,
        &[
            "assert-balance",
            "--account",
            "1200",
            "--period",
            "FY2026-P03",
            "--balance",
            "1500.00 USD",
            "--evidence",
            &tb.reviewed_invoice_oid,
            "--grant",
            "reconcile",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => return fail("FA-ACC-14", title, e),
    };
    let exact_cr = match runner.fa_book(
        &tb.book,
        &[
            "assert-balance",
            "--account",
            "1000",
            "--period",
            "FY2026-P03",
            "--balance",
            "-1500.00 USD",
            "--evidence",
            &tb.reviewed_invoice_oid,
            "--grant",
            "reconcile",
        ],
        None,
    ) {
        Ok(r) => r,
        Err(e) => return fail("FA-ACC-14", title, e),
    };

    let exact_cr_seq = exact_cr
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);

    // Read-only trial balance snapshot (without `--certify`, which itself records a certification
    // event and advances `known_at`).
    let tb_before = match runner.fa_book(&tb.book, &["tb", "--period", "FY2026-P03"], None) {
        Ok(r) => r,
        Err(e) => return fail("FA-ACC-14", title, e),
    };
    let seq_before = tb_before
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);

    // 2. +-1 minor-unit perturbations on both debit and credit accounts must refuse FA-REF-140 (exit 3).
    let perturbations = [
        ("1200", "1500.01 USD"),
        ("1200", "1499.99 USD"),
        ("1000", "-1500.01 USD"),
        ("1000", "-1499.99 USD"),
    ];
    let mut pm1_ok = true;
    let mut pm1_details = Vec::with_capacity(perturbations.len());
    for (acct, bal) in perturbations {
        let res = match runner.fa_book(
            &tb.book,
            &[
                "assert-balance",
                "--account",
                acct,
                "--period",
                "FY2026-P03",
                "--balance",
                bal,
                "--evidence",
                &tb.reviewed_invoice_oid,
                "--grant",
                "reconcile",
            ],
            None,
        ) {
            Ok(r) => r,
            Err(e) => return fail("FA-ACC-14", title, e),
        };
        let code = res.refusal_code().unwrap_or("none").to_string();
        let ref_seq = res
            .events
            .first()
            .and_then(|e| e.get("coordinate"))
            .and_then(|c| c.get("known_at"))
            .and_then(JsonVal::as_i64);
        if res.exit_code != 3
            || code != "FA-REF-140"
            || (ref_seq.is_some() && ref_seq != seq_before)
        {
            pm1_ok = false;
        }
        pm1_details.push(format!("{acct}@{bal}=>{code}(exit {})", res.exit_code));
    }

    let tb_after = match runner.fa_book(&tb.book, &["tb", "--period", "FY2026-P03"], None) {
        Ok(r) => r,
        Err(e) => return fail("FA-ACC-14", title, e),
    };
    let seq_after = tb_after
        .events
        .first()
        .and_then(|e| e.get("coordinate"))
        .and_then(|c| c.get("known_at"))
        .and_then(JsonVal::as_i64);

    let dr_attested =
        exact_dr.exit_code == 0 && exact_dr.event_data("attestation_recorded").is_some();
    let cr_attested =
        exact_cr.exit_code == 0 && exact_cr.event_data("attestation_recorded").is_some();
    let unchanged_fold = tb_before.exit_code == 0
        && tb_after.exit_code == 0
        && seq_before.is_some()
        && exact_cr_seq == seq_before
        && seq_before == seq_after
        && tb_before.stdout == tb_after.stdout;

    if dr_attested && cr_attested && pm1_ok && unchanged_fold {
        AccResult {
            id: "FA-ACC-14",
            title,
            verdict: Verdict::Pass,
            evidence: format!(
                "Exact debit (+1500.00 USD on 1200) and credit (-1500.00 USD on 1000) recorded RegisterEquals attestations (exit 0); all four +-1 minor-unit perturbations refused FA-REF-140 (exit 3: {}); known_at ({:?}) and read-only TB fold bytes ({} B) stayed unchanged.",
                pm1_details.join(", "),
                seq_before,
                tb_before.stdout.len()
            ),
            metrics: vec![
                (
                    "exact_debit_exit".to_string(),
                    exact_dr.exit_code.to_string(),
                ),
                (
                    "exact_credit_exit".to_string(),
                    exact_cr.exit_code.to_string(),
                ),
                ("pm1_all_fa_ref_140".to_string(), "true".to_string()),
                ("known_at_unchanged".to_string(), format!("{seq_before:?}")),
            ],
        }
    } else {
        fail(
            "FA-ACC-14",
            title,
            format!(
                "dr_attested={dr_attested} (exit {}), cr_attested={cr_attested} (exit {}), pm1_ok={pm1_ok} [{}], unchanged_fold={unchanged_fold} (exact_cr_seq={exact_cr_seq:?}, seq {:?} -> {:?}, stdout_eq={})",
                exact_dr.exit_code,
                exact_cr.exit_code,
                pm1_details.join(", "),
                seq_before,
                seq_after,
                tb_before.stdout == tb_after.stdout
            ),
        )
    }
}

fn fail(id: &'static str, title: &'static str, detail: String) -> AccResult {
    AccResult {
        id,
        title,
        verdict: Verdict::Fail,
        evidence: detail,
        metrics: vec![],
    }
}

/// Computes the nearest-rank percentile in milliseconds from a non-empty latency slice.
pub fn percentile_ms(samples: &[f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p.clamp(0.0, 1.0) * sorted.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[rank]
}

/// Ordinary least squares slope (ms per existing entry) for `FA-ACC-09` growth bound.
pub fn linear_regression_slope_ms_per_entry(points: &[(f64, f64)]) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }
    let n = points.len() as f64;
    let mean_x = points.iter().map(|&(x, _)| x).sum::<f64>() / n;
    let mean_y = points.iter().map(|&(_, y)| y).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for &(x, y) in points {
        let dx = x - mean_x;
        num += dx * (y - mean_y);
        den += dx * dx;
    }
    if den == 0.0 { 0.0 } else { num / den }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_percentile_and_ols_slope_known_answers() {
        let vals: Vec<f64> = (1..=100).map(f64::from).collect();
        assert!((percentile_ms(&vals, 0.50) - 50.0).abs() < 1e-9);
        assert!((percentile_ms(&vals, 0.99) - 99.0).abs() < 1e-9);

        // Exact line y = 10 + 0.015 * x
        let pts: Vec<(f64, f64)> = (0..100)
            .map(|i| {
                let x = f64::from(i * 1000);
                (x, 10.0 + 0.015 * x)
            })
            .collect();
        let slope = linear_regression_slope_ms_per_entry(&pts);
        assert!((slope - 0.015).abs() < 1e-12);
    }
}
