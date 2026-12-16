//! Determinism: BitwisePortable
//! DESIGN (bd-7ehc.1, §20.4). R0 arithmetic on a single declared stream of contained Au.
//! A printed ratio can reproduce exactly even when opposing deviations warrant review.

use fmine_calib::record::Quarter;
use fmine_flow::ffactors::{
    ExactPosteriorTriplet, FFactorDefinition, FFactorFamily, decompose_f3, format_exact_pct_4dp,
    parse_ffactor_registry,
};
use fmine_flow::r0_parity::{SitePackRow, run_r0_site_parity};
use fmine_registry::toml_subset::TomlRow;

use super::{
    Digest32, Envelope, ExactQty, Path, Refusal, RefusalCode, SourceAnchor, TomlDoc, TomlField,
    TomlValue, VERB, exceeds_tolerance, field, fraction, input_error, keys, label, markdown_cell,
    physical, quantity, quote, worksheet_input,
};

pub(super) const SCHEMA: &str = "fmine.gold-pack.v1";
const PROFILE: &str = "open_pit_standard";
const LIMITS: &str = "Assumed inputs, uncalibrated. Exact comparisons conditional on one declared stream and its stock movements. Measurement error, mixing and causes remain unresolved. No site attestation or period close.";

fn mismatch(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::SupportMismatch102, detail)
}

fn convention(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}

fn kg(q: ExactQty) -> String {
    if q.den() == 1 {
        q.num().to_string()
    } else {
        fraction(q)
    }
}

fn definitions<'a>(
    top: &[TomlField],
    registry: &'a [FFactorDefinition],
) -> Result<[&'a FFactorDefinition; 3], Refusal> {
    use FFactorFamily::{F1, F2, F3};
    let resolve = |key, family, numerator, denominator, support| {
        let requested = label(top, key)?;
        registry
            .iter()
            .find(|d| {
                d.versioned_key() == requested
                    && d.site_profile == PROFILE
                    && d.family == family
                    && d.quantity_basis == "contained_au"
                    && d.numerator_node == numerator
                    && d.denominator_node == denominator
                    && d.support == support
                    && d.requires_stockpile_adjustment == (family != F1)
            })
            .ok_or_else(|| {
                convention(format!(
                    "incompatible or unknown {key} '{requested}' for {PROFILE} contained Au"
                ))
            })
    };
    Ok([
        resolve(
            "f1_key",
            F1,
            "grade_control",
            "resource_model",
            "mined_polygon_period",
        )?,
        resolve("f2_key", F2, "mill_feed", "grade_control", "plant_period")?,
        resolve("f3_key", F3, "mill_feed", "resource_model", "plant_period")?,
    ])
}

struct Balance {
    quarter: Quarter,
    model: ExactQty,
    gc: ExactQty,
    mill: ExactQty,
    opening: ExactQty,
    closing: ExactQty,
    delivered: ExactQty,
}

impl Balance {
    fn read(row: &TomlRow, previous: Option<&Self>) -> Result<Self, Refusal> {
        if row.table != "quarter" {
            return Err(input_error(format!(
                "expected [[quarter]] at line {}",
                row.line
            )));
        }
        let fields = &row.fields;
        keys(
            fields,
            &[
                "period",
                "resource_au_kg",
                "grade_control_au_kg",
                "mill_feed_au_kg",
                "opening_au_kg",
                "closing_au_kg",
                "pack_f1_ratio",
                "pack_f2_ratio",
                "pack_f3_ratio",
            ],
        )?;
        let period = label(fields, "period")?;
        let quarter = Quarter::parse(period)
            .filter(|q| q.year > 0)
            .ok_or_else(|| input_error(format!("expected YYYYQ1 through YYYYQ4, got {period}")))?;
        let amount = |key| {
            let value = quantity(fields, key)?;
            if value.signum() < 0 {
                return Err(physical(format!("{period} negative {key}")));
            }
            Ok(value)
        };
        let model = amount("resource_au_kg")?;
        let gc = amount("grade_control_au_kg")?;
        let mill = amount("mill_feed_au_kg")?;
        let opening = amount("opening_au_kg")?;
        let closing = amount("closing_au_kg")?;
        if let Some(prev) = previous {
            if prev.quarter.next() != quarter {
                return Err(mismatch(format!(
                    "{period} breaks consecutive quarter order"
                )));
            }
            if prev.closing != opening {
                return Err(mismatch(format!(
                    "{period} opening stock differs from prior close"
                )));
            }
        }
        let change = closing.checked_sub(opening).map_err(physical)?;
        let delivered = gc.checked_sub(change).map_err(physical)?;
        if [model, gc, delivered].iter().any(|q| q.signum() <= 0) {
            return Err(physical(format!(
                "{period} requires positive resource, grade control and stock-adjusted delivery"
            )));
        }
        Ok(Self {
            quarter,
            model,
            gc,
            mill,
            opening,
            closing,
            delivered,
        })
    }
}

pub(super) fn run(
    doc: &TomlDoc,
    source: &SourceAnchor,
    bytes: usize,
    root: &Path,
) -> Result<Envelope, Refusal> {
    let top = &doc.top;
    keys(
        top,
        &[
            "schema",
            "site",
            "site_profile",
            "mine_stream",
            "mill_stream",
            "ownership_basis",
            "f1_key",
            "f2_key",
            "f3_key",
            "pack_tolerance_bps",
        ],
    )?;
    if doc.rows.is_empty() {
        return Err(input_error("expected at least one [[quarter]]"));
    }
    let site = label(top, "site")?;
    let stream = label(top, "mine_stream")?;
    if stream != label(top, "mill_stream")? {
        return Err(mismatch(
            "mine_stream and mill_stream must identify the same material",
        ));
    }
    if label(top, "site_profile")? != PROFILE || label(top, "ownership_basis")? != "project_100_pct"
    {
        return Err(convention(
            "gold pack requires open_pit_standard on project_100_pct basis",
        ));
    }
    let rounding = match field(top, "pack_tolerance_bps")? {
        TomlValue::Int(n @ 0..=10_000) => *n as u32,
        _ => {
            return Err(physical(
                "pack_tolerance_bps must be an integer in 0..=10000",
            ));
        }
    };
    let (text, registry) = worksheet_input::read(
        &root.join("registries/ffactors.toml"),
        "factor registry",
        1024 * 1024,
    )?;
    let defs = parse_ffactor_registry(&text).map_err(|e| e.to_refusal())?;
    let [f1, f2, f3] = definitions(top, &defs)?;
    let threshold = f3.mutual_comp_tol_bps;
    let tolerance = ExactQty::new(i128::from(threshold), 10_000).map_err(physical)?;
    let mut previous = None;
    let mut quarters = Vec::new();
    let mut matched = 0;
    let mut masked = 0;
    let mut reviews = 0;
    let mut table = String::new();
    let mut comparisons = String::new();
    let exact = |q| quote(&fraction(q));
    for row in &doc.rows {
        let b = Balance::read(row, previous.as_ref()).map_err(|mut e| {
            e.what = format!("worksheet line {}: {}", row.line, e.what);
            e
        })?;
        let period = label(&row.fields, "period")?;
        // DESIGN. The registered composite is a product. Its equivalent denominator is
        // delivered / (GC / resource), never an observation of the prior stock's provenance.
        let factor = b.gc.checked_div(b.model).map_err(physical)?;
        let equivalent = b.delivered.checked_div(factor).map_err(physical)?;
        // R0 compares exact declared values. No marginal posterior quantiles are multiplied.
        let point = |q| ExactPosteriorTriplet {
            p10: q,
            p50: q,
            p90: q,
        };
        let entry = |def: &FFactorDefinition, num, den, key| -> Result<_, Refusal> {
            Ok(SitePackRow {
                period: period.into(),
                definition_id: def.id.clone(),
                numerator: point(num),
                denominator: point(den),
                stockpile_adjusted: def.family != FFactorFamily::F1,
                published_ratio_p50: quantity(&row.fields, key)?,
                tolerance_bps: rounding,
            })
        };
        let pack = [
            entry(f1, b.gc, b.model, "pack_f1_ratio")?,
            entry(f2, b.mill, b.delivered, "pack_f2_ratio")?,
            entry(f3, b.mill, equivalent, "pack_f3_ratio")?,
        ];
        let report = run_r0_site_parity(PROFILE, &defs, None, &pack).map_err(|e| e.to_refusal())?;
        let [first, second, net] = report.rows.as_slice() else {
            return Err(physical("incomplete gold pack comparison"));
        };
        let decomposition =
            decompose_f3(first.computed.clone(), second.computed.clone(), threshold)
                .map_err(|e| e.to_refusal())?;
        if decomposition.f3_product != net.computed.ratio {
            return Err(mismatch(format!(
                "{period} composite disagrees with component product"
            )));
        }
        let compensation = decomposition.mutual_compensation_detected;
        masked += usize::from(compensation);
        let mut review = !report.all_reproduced;
        let mut factors = Vec::new();
        for (r, def) in report.rows.iter().zip([f1, f2, f3]) {
            let ratio = r.computed.ratio.p50;
            let off = exceeds_tolerance(
                ratio
                    .checked_sub(ExactQty::from_integer(1))
                    .map_err(physical)?,
                tolerance,
            )?;
            review |= off;
            matched += usize::from(r.within_tolerance);
            factors.push(format!(
                r#"{{"key":{},"support":{},"locator":{},"ratio":{},"pack_ratio":{},"absolute_difference":{},"reproduced":{},"outside_review_band":{off}}}"#,
                quote(&r.registry_key), quote(&def.support), quote(&def.source_locator),
                exact(ratio), exact(r.published_ratio_p50), exact(r.abs_diff), r.within_tolerance,
            ));
            comparisons.push_str(&format!(
                "| {period} | {} | {} | {} | {} | {} |\n",
                markdown_cell(&r.registry_key),
                format_exact_pct_4dp(ratio),
                format_exact_pct_4dp(r.published_ratio_p50),
                if r.within_tolerance {
                    "match"
                } else {
                    "**mismatch**"
                },
                if off { "outside" } else { "inside" }
            ));
        }
        reviews += usize::from(review);
        let residual = b.mill.checked_sub(b.delivered).map_err(physical)?;
        let finding = if compensation {
            "**offsetting deviations**"
        } else if review {
            "review"
        } else {
            "–"
        };
        table.push_str(&format!(
            "| {period} | {} | {} | {} | {} | {} | {} | {} | {} | {finding} |\n",
            row.line,
            kg(b.model),
            kg(b.gc),
            kg(b.opening),
            kg(b.closing),
            kg(b.delivered),
            kg(b.mill),
            kg(residual)
        ));
        quarters.push(format!(
            r#"{{"period":{},"worksheet_line":{},"resource_au_kg":{},"grade_control_au_kg":{},"opening_au_kg":{},"closing_au_kg":{},"delivered_au_kg":{},"mill_feed_au_kg":{},"mill_minus_delivery_au_kg":{},"factors":[{}],"mutual_compensation":{compensation},"review":{review}}}"#,
            quote(period), row.line, exact(b.model), exact(b.gc), exact(b.opening), exact(b.closing),
            exact(b.delivered), exact(b.mill), exact(residual), factors.join(","),
        ));
        previous = Some(b);
    }
    let count = quarters.len();
    let total = count * 3;
    let payload = format!(
        r#"{{"schema":"fmine.gold-pack-result.v1","source":{},"registry":{},"site":{},"stream":{},"site_profile":"{PROFILE}","ownership_basis":"project_100_pct","evidence":"assumed","calibration":"uncalibrated","confidentiality":"internal","pack_tolerance_bps":{rounding},"review_band_bps":{threshold},"reproduced":{matched},"comparisons":{total},"all_reproduced":{},"review_count":{reviews},"compensation_count":{masked},"quarters":[{}]}}"#,
        worksheet_input::source_json(source, bytes),
        worksheet_input::source_json(&registry, text.len()),
        quote(site),
        quote(stream),
        matched == total,
        quarters.join(","),
    );
    let mut env = Envelope::ok(VERB, payload, vec![]);
    env.no_claim = Some(LIMITS);
    env.rendered_markdown = Some(format!(
        "# Gold reconciliation · {} · {}\n\n{matched} of {total} pack ratios reproduced within {rounding} bp. {reviews} of {count} quarters need review. {masked} show offsetting deviations.\n\n\
         100% project basis, kg of contained Au. Delivery is grade control plus opening stock minus closing stock. Check the stock surveys and mill weights for large residuals.\n\n\
         | Quarter | Line | Resource | Grade control | Opening | Closing | Delivery | Mill | Mill − delivery | Finding |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---|\n{table}\n\
         The composite multiplies grade control / resource by mill / delivery. Review any pack mismatch or deviation over {threshold} bp from 100%. Percentages are rounded for display.\n\n\
         | Quarter | Definition | Calculated | Pack | Comparison | Review band |\n|---|---|---:|---:|---|---|\n{comparisons}\n\
         Worksheet {} (SHA-256 `{}`). Registry {} (SHA-256 `{}`).\n\n{LIMITS}\n",
        markdown_cell(site),
        markdown_cell(stream),
        markdown_cell(&source.artifact_path),
        Digest32(source.artifact_sha256),
        markdown_cell(&registry.artifact_path),
        Digest32(registry.artifact_sha256)
    ));
    Ok(env)
}
