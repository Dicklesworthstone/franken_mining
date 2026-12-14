//! DESIGN (bd-7ehc). Report support gaps separately from statement parity.
//! Determinism: Exact

use super::{Evidence, MetBalanceMonth, RecoveryLedImportFile, Refusal, fmt_exact, quoted};
use crate::worksheet_input::markdown_cell as md;
use fmine_acctpack::composites::statement_cut;
use std::fmt::Write as _;

const LIMIT: &str = "Conditional on the declared whole-period composites and project dry tonnes. Calendar cuts assume continuous operation at the logged interval. This arithmetic check does not validate lab controls or sample quality. A residual before inventory changes does not establish metal loss or sampler bias.";

pub(super) fn report(
    months: &[MetBalanceMonth],
    evidence: &Evidence,
    files: &[RecoveryLedImportFile],
    linked: bool,
) -> Result<(String, String), Refusal> {
    if !linked {
        return Ok(("null".into(), "\nNo composite comparison requested. Supply COMPOSITE_SAMPLE_ID on each balance stream and SAMPLE_ID on sampler and assay records.\n".into()));
    }
    for file in files {
        file.check_composite_basis()?;
    }
    let mut text = format!("\n## Composite assays at statement close\n\n{LIMIT}\n");
    let mut rows = Vec::new();
    let mut held = 0;
    let mut review = 0;
    for month in months {
        let species = month.species.as_str();
        let cut = statement_cut(month)?;
        let header = format!(
            r#""period":{},"species":{},"cut_ns":{cut}"#,
            quoted(&month.period),
            quoted(species)
        );
        let close = if cut % fmine_time::NS_PER_SEC == 0 {
            fmine_calib::record::format_utc(cut / fmine_time::NS_PER_SEC)
        } else {
            format!("{cut} ns UTC since epoch")
        };
        let _ = writeln!(
            text,
            "\n### {} · {} · close {close}\n",
            md(&month.period),
            md(species)
        );
        let c = match evidence.compare(month) {
            Ok(comparison) => comparison,
            Err(error) => {
                held += 1;
                let _ = writeln!(text, "**Held** · {} · {}", error.code, md(&error.what));
                rows.push(format!(r#"{{{header},"status":"held","comparison":null,"refusal":{{"code":"{}","what":{},"fix":{}}}}}"#,
                    error.code, quoted(&error.what), quoted(error.fix)));
                continue;
            }
        };
        let mut streams = Vec::new();
        text.push_str("| Stream | Sample | Certificate | Balance / sampler / lab rows | Balance metal (t) | Composite metal (t) | Change (t) | Logged / calendar cuts |\n|---|---|---|---|---:|---:|---:|---:|\n");
        for s in &c.streams {
            let role = s.role.as_str();
            let sample = &s.assay.sample_id;
            let cert = &s.assay.certificate;
            let period = s.sampler.stamp.physical_valid_time();
            let balance = fmt_exact(s.balance_t);
            let assay = fmt_exact(s.assay_t);
            let delta = fmt_exact(s.difference_t);
            streams.push(format!(r#"{{"stream":"{role}","sample_id":{},"lot_id":{},"sampler_id":{},"certificate":{},"increments":{},"cut_interval_s":{},"calendar_cuts":{},"balance_row":{},"sampler_row":{},"assay_row":{},"physical_start_ns":{},"physical_end_ns":{},"sampler_available_ns":{},"assay_available_ns":{},"balance_metal_t":"{balance}","assay_metal_t":"{assay}","assay_minus_balance_t":"{delta}"}}"#,
                quoted(sample), quoted(&s.sampler.lot), quoted(&s.sampler.sampler_id), quoted(cert),
                s.sampler.increments, s.sampler.cut_interval_s, s.calendar_cuts,
                s.balance_row, s.sampler_row, s.assay_row, period.start_ns, period.end_ns,
                s.sampler.stamp.availability_time(), s.assay.stamp.availability_time()));
            let _ = writeln!(
                text,
                "| {role} | {} | {} | {} / {} / {} | {balance} | {assay} | {delta} | {} / {} |",
                md(sample),
                md(cert),
                s.balance_row,
                s.sampler_row,
                s.assay_row,
                s.sampler.increments,
                s.calendar_cuts
            );
        }
        let (status, next) = if let Some(action) = c.next_check() {
            review += 1;
            ("review", action)
        } else {
            (
                "consistent",
                "The figures agree. Shared sampling bias still requires an independent check.",
            )
        };
        let rate = fmt_exact(c.recovery_pct);
        let dry = fmt_exact(c.dry_residual_t);
        let metal = fmt_exact(c.unaccounted_t);
        let rounding = if c.matches_printed {
            "inside"
        } else {
            "outside"
        };
        let shown = if 10_000 % c.recovery_pct.den() == 0 {
            // Recovery is bounded to [0,100]. Show a decimal only when exact.
            let scaled = c.recovery_pct.num() * (10_000 / c.recovery_pct.den());
            format!("{}.{:04}", scaled / 10_000, scaled % 10_000)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        } else {
            rate.clone()
        };
        let _ = writeln!(
            text,
            "\n**{status}** · {} recovery {shown}% ({rounding} printed interval). Feed less products is {dry} dry t and {metal} t of metal. {next}",
            c.formula.replace('_', " ")
        );
        rows.push(format!(r#"{{{header},"status":"{status}","next_check":{},"comparison":{{"formula":"{}","recovery_pct":"{rate}","matches_printed":{},"dry_residual_t":"{dry}","unaccounted_t":"{metal}","streams":[{}]}}}}"#,
            quoted(next), c.formula, c.matches_printed, streams.join(",")));
    }
    let total = rows.len();
    let _ = writeln!(
        text,
        "\n{total} period/species rows · {review} for review · {held} held."
    );
    Ok((
        format!(
            r#"{{"basis":"project_total","evidence":"assumed","total":{total},"held":{held},"review":{review},"months":[{}],"limits":{}}}"#,
            rows.join(","),
            quoted(LIMIT)
        ),
        text,
    ))
}
