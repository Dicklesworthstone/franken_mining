//! DESIGN (bd-7ehc). Compare one costed concentrate store with the named source exports.
//! Determinism: Exact

use super::{
    MetBalanceMonth, Path, RecoveryLedImportFile, Refusal, RefusalCode, Species, display,
    fmt_exact, quoted, restatement,
};
use crate::{
    stock_value,
    worksheet_input::{markdown_cell as md, read},
};
use fmine_acctpack::{
    custody::{Check, Count, Mass, review},
    stockpile::Fields,
};
use fmine_core::Digest32;
use std::fmt::Write as _;

const LIMIT: &str = "Retrospective comparison on declared whole lots, 100% project basis. Costs follow booked dry tonnes in posting order. No cost is assigned to a discrepancy. A common store does not identify which production batch supplied a shipment.";

fn mass(m: Mass) -> String {
    format!(
        r#"{{"dry_t":"{}","cu_t":"{}"}}"#,
        fmt_exact(m.dry_t),
        fmt_exact(m.cu_t)
    )
}

fn line(out: &mut String, label: &str, check: &Check) -> String {
    let status = if check.differs() {
        "review"
    } else {
        "consistent"
    };
    let _ = writeln!(
        out,
        "| {} | {} | {} | {} | {} | {} | {} | {} | {status} |",
        md(label),
        display(check.book.dry_t),
        display(check.external.dry_t),
        display(check.difference.dry_t),
        display(check.book.cu_t),
        display(check.external.cu_t),
        display(check.difference.cu_t),
        display(check.cost_usd)
    );
    format!(
        r#"{{"status":"{status}","book":{},"external":{},"external_minus_book":{},"book_cost_usd":"{}"}}"#,
        mass(check.book),
        mass(check.external),
        mass(check.difference),
        fmt_exact(check.cost_usd)
    )
}

pub(super) fn report(
    path: &Path,
    months: &[MetBalanceMonth],
    balance: &RecoveryLedImportFile,
    settled: &RecoveryLedImportFile,
) -> Result<(String, String), Refusal> {
    let (text, mut anchor) = read(path, "concentrate stock worksheet", 1024 * 1024)?;
    let sha = Digest32(anchor.artifact_sha256).to_hex();
    // The same bytes on another machine must produce the same stock Claims.
    anchor.artifact_path = format!("sha256:{sha}");
    let (book, row) = stock_value::custody_book(&text, &anchor)?;
    let mut fields = Fields::new(format!("custody line {}", row.line), &row.fields);
    for (key, file) in [("balance_sha256", balance), ("shipment_sha256", settled)] {
        if fields.text(key)? != file.source_sha256 {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!("{key} does not identify this export. Check the source vintage"),
            ));
        }
    }
    let period = fields.text("period")?;
    let count = Count {
        id: fields.text("count_id")?.into(),
        at_ns: fields.instant("count_at_ns")?,
        dry_t: fields.quantity("count_dry_t")?,
        cu_kg: fields.quantity("count_cu_kg")?,
        review_ns: fields.instant("review_ns")?,
    };
    fields.finish()?;
    balance.check_composite_basis()?;
    let month = months
        .iter()
        .find(|m| m.period == period && m.species == Species::CuT)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NoClaimInDomain201,
                format!("no CuT statement for {period}"),
            )
        })?;
    let rows = restatement::observations(settled)?;
    let r = review(&book.stock, &book.terms, month, &rows, &count)?;
    let stock = &r.physical.value;
    let account = stock.accounts.keys().next().ok_or_else(|| {
        Refusal::new(RefusalCode::NotObservable202, "missing concentrate account")
    })?;
    let (status, action) = if r.receipts.differs() {
        (
            "review",
            "Check the plant concentrate total against the store receipt tickets and cutoff.",
        )
    } else if r.issues.iter().any(|lot| lot.check.differs()) {
        (
            "review",
            "Check each flagged issue against the final weight and assay. Verify whether settlement adjustments belong in the stock book.",
        )
    } else if r.closing.differs() {
        (
            "review",
            "Check the closing count and look for missing or misdated movements.",
        )
    } else {
        (
            "consistent",
            "Receipts, issues and closing count agree on the supplied dry mass and contained copper.",
        )
    };
    let mut out = format!(
        "\n## Concentrate stock · {} · {}\n\n**{status}** · {action}\n\n{} opened with {} dry t and {} t Cu at {} USD. Differences are external minus book, in tonnes.\n\n| Comparison | Book dry | External dry | Δ dry | Book Cu | External Cu | Δ Cu | Book cost USD | Status |\n|---|---:|---:|---:|---:|---:|---:|---:|---|\n",
        md(&stock.site),
        md(period),
        md(account),
        display(r.opening.dry_t),
        display(r.opening.cu_t),
        display(r.opening_usd)
    );
    let receipts = line(&mut out, "Receipts vs plant", &r.receipts);
    let mut issues = Vec::new();
    for issue in &r.issues {
        let s = issue.shipment;
        let label = format!("{} vs settled row {}", s.lot, s.source_row);
        let check = line(&mut out, &label, &issue.check);
        issues.push(format!(
            r#"{{"lot_id":{},"issued_ns":{},"settled_row":{},"check":{check}}}"#,
            quoted(&s.lot),
            issue.issued_ns,
            s.source_row
        ));
    }
    let closing = line(&mut out, &format!("Close vs {}", count.id), &r.closing);
    let _ = writeln!(
        out,
        "\nUsing opening stock plus plant production less settled shipments, the count differs from expected stock by **{} dry t and {} t Cu** (count minus expected). Total issued cost was {} USD.\n\nReviewed at {}. Stock worksheet SHA-256: {}.\n\n{LIMIT}",
        display(r.residual.dry_t),
        display(r.residual.cu_t),
        display(r.issued_usd),
        stock_value::utc_time(count.review_ns),
        sha
    );
    let json = format!(
        concat!(
            r#"{{"status":"{}","next_check":{},"site":{},"account":{},"period":{},"ownership":"project_total","#,
            r#""start_ns":{},"end_ns":{},"review_ns":{},"count_id":{},"worksheet_sha256":"{}","#,
            r#""balance_sha256":"{}","shipment_sha256":"{}","physical_claim":"{}","cost_claim":"{}","#,
            r#""opening":{},"opening_cost_usd":"{}","receipts":{},"issues":[{}],"issued_cost_usd":"{}","#,
            r#""closing":{},"count_minus_expected":{},"limits":{}}}"#
        ),
        status,
        quoted(action),
        quoted(&stock.site),
        quoted(account),
        quoted(period),
        stock.start_ns,
        stock.end_ns,
        count.review_ns,
        quoted(&count.id),
        sha,
        balance.source_sha256,
        settled.source_sha256,
        r.physical.claim_id,
        r.valuation.claim_id,
        mass(r.opening),
        fmt_exact(r.opening_usd),
        receipts,
        issues.join(","),
        fmt_exact(r.issued_usd),
        closing,
        mass(r.residual),
        quoted(LIMIT)
    );
    Ok((json, out))
}
