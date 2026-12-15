//! DESIGN (bd-waw3). Source-bound comparison of provisional and settled shipment records.
//! Determinism: Exact

use super::{
    RecoveryLedImportFile, Refusal, RefusalCode, TonneUnit, cell, dec,
    dry_tonnes_from_wet_and_moisture, fmt_exact, opt_cell, pct_frac, quoted, stamp, unit_of,
};
use crate::worksheet_input;
use fmine_metalacct::shipment_restatement::{Comparison, Observation, compare};
use std::fmt::Write as _;

mod invoice;

pub(super) fn observations(file: &RecoveryLedImportFile) -> Result<Vec<Observation>, Refusal> {
    let tonnes =
        |column, raw| TonneUnit::parse(unit_of(file, column)?)?.to_tonnes(dec(raw, column, false)?);
    let mut observations = Vec::with_capacity(file.admitted_rows.len());
    for (index, row) in file.admitted_rows.iter().enumerate() {
        let dry_t = tonnes("DRY_TONNES", cell(row, "DRY_TONNES")?)?;
        match (opt_cell(row, "WET_TONNES"), opt_cell(row, "MOISTURE_PCT")) {
            (Some(wet), Some(moisture)) => {
                let moisture = pct_frac(file, moisture, "MOISTURE_PCT")?;
                let derived =
                    dry_tonnes_from_wet_and_moisture(tonnes("WET_TONNES", wet)?, moisture)?;
                if derived != dry_t {
                    return Err(Refusal::new(
                        RefusalCode::Conservation101,
                        format!(
                            "shipment row {} has conflicting wet and dry tonnes",
                            row.row_index
                        ),
                    ));
                }
            }
            (None, None) => {}
            _ => {
                return Err(Refusal::new(
                    RefusalCode::NotObservable202,
                    format!(
                        "shipment row {} requires both wet tonnes and moisture for a wet-to-dry check",
                        row.row_index
                    ),
                ));
            }
        }
        let time = stamp(row, index as u64 + 1)?;
        let physical = time.physical_valid_time();
        observations.push(Observation {
            lot: cell(row, "LOT_ID")?.into(),
            source_row: row.row_index,
            start_ns: physical.start_ns,
            end_ns: physical.end_ns,
            availability_ns: time.availability_time(),
            dry_t,
            settlement_cu_fraction: pct_frac(
                file,
                cell(row, "SETTLEMENT_CU_PCT")?,
                "SETTLEMENT_CU_PCT",
            )?,
        });
    }
    Ok(observations)
}

fn observation_json(row: &Observation) -> String {
    format!(
        r#"{{"row":{},"availability_ns":{},"dry_t":"{}","settlement_cu_fraction":"{}"}}"#,
        row.source_row,
        row.availability_ns,
        fmt_exact(row.dry_t),
        fmt_exact(row.settlement_cu_fraction)
    )
}

pub(super) fn report(
    prior: Option<&RecoveryLedImportFile>,
    final_file: &RecoveryLedImportFile,
) -> Result<(String, String), Refusal> {
    let settled_terms = final_file.check_shipment_basis()?;
    let prior_terms = prior
        .map(RecoveryLedImportFile::check_shipment_basis)
        .transpose()?;
    let commercial = settled_terms || prior_terms == Some(true);
    if prior.is_none() && !commercial {
        return Ok(("null".into(), String::new()));
    }
    let before = prior.map(observations).transpose()?.unwrap_or_default();
    let after = observations(final_file)?;
    let mut items = Vec::new();
    let mut md = prior.map_or_else(String::new, |prior| format!(
        "\n## Provisional shipment restatements\n\nProvisional CAS `{}`. Settled CAS `{}`. Both grades use SETTLEMENT_CU_PCT on dry tonnes.\n\n| Lot | Physical interval (ns) | Provisional row | Settled row | Dry weight effect (t Cu) | Assay effect (t Cu) | Total change (t Cu) |\n|---|---|---:|---:|---:|---:|---:|\n",
        prior.source_cas_root.to_hex(),
        final_file.source_cas_root.to_hex()
    ));
    let mut invoices = String::new();
    if commercial {
        let _ = writeln!(
            invoices,
            "\n## Copper invoice review\n\n{}\n",
            invoice::LIMIT
        );
    }
    for item in compare(&before, &after)? {
        let (row, status, previous, current, adjustments) = match &item {
            Comparison::Matched(p, s, a) => (*s, "matched", Some(*p), Some(*s), Some(a)),
            Comparison::ProvisionalOnly(p) => (*p, "provisional_only", Some(*p), None, None),
            Comparison::SettledOnly(s) => (*s, "settled_only", None, Some(*s), None),
        };
        let invoice = if commercial {
            invoice::render(
                &mut invoices,
                &item,
                row,
                previous.zip(prior),
                current.map(|s| (s, final_file)),
            )
        } else {
            "null".into()
        };
        let delta = adjustments.map_or_else(|| "null".into(), |a| format!(
            r#"{{"provisional_cu_t":"{}","settled_cu_t":"{}","dry_weight_effect_t":"{}","assay_effect_t":"{}","total_change_t":"{}"}}"#,
            fmt_exact(a.provisional_cu_t),fmt_exact(a.settled_cu_t),fmt_exact(a.dry_weight_effect_t),fmt_exact(a.assay_effect_t),fmt_exact(a.total_change_t)));
        items.push(format!(r#"{{"lot_id":{},"physical_start_ns":{},"physical_end_ns":{},"status":"{status}","provisional":{},"settled":{},"adjustment":{delta},"invoice":{invoice}}}"#,
            quoted(&row.lot),row.start_ns,row.end_ns,previous.map_or_else(|| "null".into(),observation_json),current.map_or_else(|| "null".into(),observation_json)));
        if prior.is_none() {
            continue;
        }
        let effects = adjustments.map_or_else(
            || "— | — | —".into(),
            |a| {
                format!(
                    "{} | {} | {}",
                    fmt_exact(a.dry_weight_effect_t),
                    fmt_exact(a.assay_effect_t),
                    fmt_exact(a.total_change_t)
                )
            },
        );
        let index =
            |r: Option<&Observation>| r.map_or_else(|| "—".into(), |v| v.source_row.to_string());
        let _ = writeln!(
            md,
            "| {} | {}..{} | {} | {} | {effects} |",
            worksheet_input::markdown_cell(&row.lot),
            row.start_ns,
            row.end_ns,
            index(previous),
            index(current)
        );
    }
    md.push_str(&invoices);
    let limits = if commercial {
        quoted(invoice::LIMIT)
    } else {
        "null".into()
    };
    Ok((
        format!(
            r#"{{"assay_column":"SETTLEMENT_CU_PCT","basis":"dry_tonnes","provisional_source":{},"settled_source":{},"invoice_limits":{limits},"lots":[{}]}}"#,
            prior.map_or_else(|| "null".into(), RecoveryLedImportFile::to_log_json),
            final_file.to_log_json(),
            items.join(",")
        ),
        md,
    ))
}
