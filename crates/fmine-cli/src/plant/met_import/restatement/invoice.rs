//! DESIGN (bd-7ehc). Reconcile the two source invoices without assigning
//! shipment value to the plant balance or implying a cash receipt.
//! Determinism: Exact

use super::{
    Comparison, Observation, RecoveryLedImportFile, Refusal, RefusalCode, cell, dec, fmt_exact,
    quoted,
};
use crate::worksheet_input::markdown_cell;
use fmine_metalacct::shipment_restatement::{Invoice, InvoiceTerms};
use fmine_units::ExactQty;
use std::fmt::Write as _;

pub(super) const LIMIT: &str = "Assumed terms for whole copper lots at 100% project basis, exact USD before rounding. Gross changes replace dry weight, assay, payability and price in order. Charge effects are changes in total deductions with the seller's sign. This check establishes neither payment nor a link to plant losses.";

type Source<'a> = (&'a Observation, &'a RecoveryLedImportFile);

fn terms((observation, file): Source<'_>) -> Result<InvoiceTerms, Refusal> {
    // Quarantine preserves CSV order. A source row number includes the header.
    let rows = &file.admitted_rows;
    let row = rows
        .binary_search_by_key(&observation.source_row, |r| r.row_index)
        .ok()
        .and_then(|i| rows.get(i))
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NoClaimInDomain201,
                "missing shipment source row",
            )
        })?;
    let amount = |name| dec(cell(row, name)?, name, false);
    Ok(InvoiceTerms {
        payable_fraction: amount("CU_PAYABLE_FRACTION")?,
        price_per_payable_t: amount("PRICE_USD_PER_PAYABLE_CU_T")?,
        treatment_per_dry_t: amount("TC_USD_PER_DRY_T")?,
        refining_per_payable_t: amount("RC_USD_PER_PAYABLE_CU_T")?,
        other_deductions: amount("OTHER_DEDUCTIONS_USD")?,
        stated_net: amount("NET_INVOICE_USD")?,
    })
}

// Keep sub-cent differences exact. Never silently round to the invoice.
fn display(q: ExactQty) -> String {
    let n = q.num().unsigned_abs();
    let d = q.den() as u128;
    if 1_000_000 % d != 0 {
        return fmt_exact(q);
    }
    let digits = (n / d).to_string();
    let mut text = if q.signum() < 0 {
        "-".to_owned()
    } else {
        String::new()
    };
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(c);
    }
    if d != 1 {
        let fraction = format!(".{:06}", n % d * 1_000_000 / d);
        text.push_str(fraction.trim_end_matches('0'));
    }
    text
}

fn side(md: &mut String, name: &str, value: Option<&Invoice>) -> String {
    let Some(i) = value else { return "null".into() };
    let t = i.terms;
    let _ = writeln!(
        md,
        "| {name} | {} | {} | {} | {} | {} | {} | {} | {} |",
        display(i.payable_cu_t),
        display(i.gross),
        display(i.treatment),
        display(i.refining),
        display(t.other_deductions),
        display(i.net),
        display(t.stated_net),
        display(i.stated_minus_net)
    );
    format!(
        concat!(
            r#"{{"payable_fraction":"{}","price_usd_per_payable_cu_t":"{}","tc_usd_per_dry_t":"{}","rc_usd_per_payable_cu_t":"{}","#,
            r#""payable_cu_t":"{}","gross_usd":"{}","treatment_usd":"{}","refining_usd":"{}","other_deductions_usd":"{}","#,
            r#""calculated_net_usd":"{}","stated_net_usd":"{}","stated_minus_calculated_usd":"{}"}}"#
        ),
        fmt_exact(t.payable_fraction),
        fmt_exact(t.price_per_payable_t),
        fmt_exact(t.treatment_per_dry_t),
        fmt_exact(t.refining_per_payable_t),
        fmt_exact(i.payable_cu_t),
        fmt_exact(i.gross),
        fmt_exact(i.treatment),
        fmt_exact(i.refining),
        fmt_exact(t.other_deductions),
        fmt_exact(i.net),
        fmt_exact(t.stated_net),
        fmt_exact(i.stated_minus_net)
    )
}

pub(super) fn render(
    md: &mut String,
    item: &Comparison<'_>,
    row: &Observation,
    prior: Option<Source<'_>>,
    settled: Option<Source<'_>>,
) -> String {
    let index = |source: Option<Source<'_>>| {
        source.map_or_else(|| "—".into(), |(r, _)| r.source_row.to_string())
    };
    let _ = writeln!(
        md,
        "\n### {} · provisional row {} · settled row {}\n",
        markdown_cell(&row.lot),
        index(prior),
        index(settled)
    );
    let result = item.invoices(prior.map(terms), settled.map(terms));
    if result.provisional.is_some() || result.settled.is_some() {
        md.push_str("| Invoice | Payable Cu (t) | Gross | Treatment | Refining | Other deductions | Calculated net | Stated net | Stated less calculated |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    }
    let p = side(md, "Provisional", result.provisional.as_ref());
    let s = side(md, "Settled", result.settled.as_ref());
    let change = if let Some(c) = &result.change {
        let _ = writeln!(
            md,
            "\nStated change **{} USD**. Calculated change **{} USD**. Unexplained change **{} USD**.\n\n| Driver | Effect on net USD |\n|---|---:|",
            display(c.stated),
            display(c.calculated),
            display(c.unexplained)
        );
        let mut effects = Vec::new();
        for (driver, amount) in c.effects_usd {
            let _ = writeln!(md, "| {} | {} |", driver.replace('_', " "), display(amount));
            effects.push(format!(r#""{driver}":"{}""#, fmt_exact(amount)));
        }
        format!(
            r#"{{"effects_usd":{{{}}},"calculated_usd":"{}","stated_usd":"{}","unexplained_usd":"{}"}}"#,
            effects.join(","),
            fmt_exact(c.calculated),
            fmt_exact(c.stated),
            fmt_exact(c.unexplained)
        )
    } else {
        "null".into()
    };
    let mut refusals = Vec::new();
    for (vintage, e) in &result.refusals {
        let _ = writeln!(
            md,
            "\n**Held ({vintage})** · {} · {}",
            e.code,
            markdown_cell(&e.what)
        );
        refusals.push(format!(
            r#"{{"source":"{vintage}","code":"{}","what":{},"fix":{}}}"#,
            e.code,
            quoted(&e.what),
            quoted(e.fix)
        ));
    }
    let mismatch = [&result.provisional, &result.settled]
        .into_iter()
        .flatten()
        .any(|i| i.stated_minus_net.num() != 0);
    let (status, next) = if !refusals.is_empty() {
        (
            "held",
            "Check the flagged source rows and units. No change calculated.",
        )
    } else if mismatch {
        (
            "review",
            "Check the original invoice lines, rounding rules and deductions for each difference before attributing it to a grade change.",
        )
    } else if result.change.is_none() {
        (
            "unpaired",
            "Obtain the other invoice for the same lot and physical interval to compare changes.",
        )
    } else {
        (
            "consistent",
            "Both invoice amounts reproduce under the declared terms.",
        )
    };
    let _ = writeln!(md, "\n**{status}** · {next}");
    format!(
        r#"{{"status":"{status}","next_check":{},"provisional":{p},"settled":{s},"change":{change},"refusals":[{}]}}"#,
        quoted(next),
        refusals.join(",")
    )
}
