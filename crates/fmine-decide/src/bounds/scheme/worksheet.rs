//! Strict, source-bound TOML worksheet loader and deterministic JSON/Markdown renderer for
//! `BD-353` (`bd-dvp6`) exact piecewise compensation-formula exposure evaluation.
//! Determinism: Exact (pure `i128` rational arithmetic, canonical ordering, zero personal data).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::Rat;
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};

use super::{
    AdjustmentPolicy, AdmittedMetricBranch, CombinedBranchImage, ComponentBranchResult,
    ComponentOutcome, CrossedBreakpoint, ImageSet, LinearKnot, MetricDirection, MetricRef,
    PayoutSchedule, SCHEME_NO_CLAIM, SchemeComponent, SchemeDisposition, SchemeEvalInput,
    SchemeEvaluation, SchemeSpec, StepTier, ThresholdOp, evaluate_scheme_exposure,
    public_circular_2026_aisc_ambiguity_spec,
};

/// Schema identifier for declared compensation-scheme exposure worksheets (`BD-353`).
pub const SCHEMA: &str = "fmine.scheme-exposure.v1";

/// Maximum admitted worksheet size (1 MiB).
pub const MAX_BYTES: u64 = 1024 * 1024;

/// Machine-readable documentation block for `fmine robot-docs` (`decide scheme`).
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.scheme-exposure.v1","#,
    r#""command":"decide scheme (--input <scheme.toml> | --public-circular-2026)","#,
    r#""determinism":"Exact","#,
    r#""input":"Bounded UTF-8 quoted-string TOML (<= 1 MiB) bound by SHA-256; --public-circular-2026 evaluates the cited FY2025/2026 Circular gold AISC capture (E605-E608, OPEN-BULL-1)","#,
    r#""top_fields":["schema","scheme_id","role_reviewed_version"],"#,
    r#""tables":{"component":["id","weight","definition_id","expected_vintage","unit","direction","adjustment_policy","schedule"],"tier":["component","clause_id","threshold","op","payout_factor"],"knot":["component","clause_id","metric_value","payout_factor"],"branch":["component","branch_id","definition_id","vintage","unit","lower","upper","source_locator"]},"#,
    r#""quantities":"Quoted exact n/d fractions or plain decimals; ranges straddling thresholds are never collapsed to points","#,
    r#""guards":"Personal remuneration/identity keys refuse (FMINE-REF-303); safety/critical-control metrics refuse (G-HELM-1, FMINE-REF-109); wrong vintage refuses (FMINE-REF-502); undisclosed adjustments emit ambiguity_warning without fabricating a factor","#,
    r#""no_claim":"Exact mathematical image of a declared scheme formula over admitted metric definitions and rounding intervals. Contains no personal data, names no executive, estimates no individual award, asserts no award error, implies no issuer affiliation, and prices no safety gate (G-HELM-1)."}"#
);

const FORBIDDEN_PERSONAL_TOKENS: &[&str] = &[
    "executive",
    "person",
    "employee",
    "salary",
    "grant",
    "award",
    "recipient",
    "individual",
    "full_name",
    "email",
    "phone",
    "ceo",
    "cfo",
];

fn input_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::InputMissingOrUnreadable506, detail)
}

fn domain_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn check_no_personal_key(key: &str, line: usize) -> Result<(), Refusal> {
    let lower = key.to_ascii_lowercase();
    if FORBIDDEN_PERSONAL_TOKENS
        .iter()
        .any(|tok| lower.contains(tok))
    {
        return Err(Refusal::new(
            RefusalCode::Residency303,
            format!(
                "line {line}: personal remuneration/identity field '{key}' is forbidden in scheme specifications (BD-353)"
            ),
        ));
    }
    Ok(())
}

fn enforce_zero_personal_fields(doc: &TomlDoc) -> Result<(), Refusal> {
    for f in &doc.top {
        check_no_personal_key(&f.key, f.line)?;
    }
    for row in &doc.rows {
        check_no_personal_key(&row.table, row.line)?;
        for f in &row.fields {
            check_no_personal_key(&f.key, f.line)?;
        }
    }
    Ok(())
}

fn req_top_str<'a>(doc: &'a TomlDoc, key: &str) -> Result<&'a str, Refusal> {
    let f = doc
        .top_get(key)
        .ok_or_else(|| input_err(format!("missing required top-level key '{key}'")))?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(input_err(format!(
            "line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn req_row_str<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, Refusal> {
    let f = row.get(key).ok_or_else(|| {
        input_err(format!(
            "line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(input_err(format!(
            "line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn check_allowed_fields<'a>(
    keys: impl Iterator<Item = (usize, &'a str)>,
    allowed: &[&str],
    ctx: &str,
) -> Result<(), Refusal> {
    for (line, key) in keys {
        if !allowed.contains(&key) {
            return Err(input_err(format!(
                "line {line}: unknown key '{key}' in {ctx}"
            )));
        }
    }
    Ok(())
}

/// Parses an exact rational from a quoted `"n/d"` fraction or plain decimal string (zero `f64`).
pub fn parse_exact_rat(raw: &str, ctx: &str) -> Result<Rat, Refusal> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(domain_err(format!("{ctx}: empty rational token")));
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        let num = num_s
            .trim()
            .parse::<i128>()
            .map_err(|_| domain_err(format!("{ctx}: invalid rational numerator in '{raw}'")))?;
        let den = den_s
            .trim()
            .parse::<i128>()
            .map_err(|_| domain_err(format!("{ctx}: invalid rational denominator in '{raw}'")))?;
        if den <= 0 {
            return Err(domain_err(format!(
                "{ctx}: rational denominator must be positive in '{raw}'"
            )));
        }
        Rat::new(num, den)
            .map_err(|e| Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string()))
    } else {
        if s.contains(['e', 'E']) {
            return Err(domain_err(format!(
                "{ctx}: scientific notation '{raw}' is outside exact worksheet grammar"
            )));
        }
        Rat::from_decimal_str(s)
            .map_err(|_| domain_err(format!("{ctx}: invalid exact decimal/fraction '{raw}'")))
    }
}

fn parse_direction(raw: &str, line: usize) -> Result<MetricDirection, Refusal> {
    match raw {
        "higher_better" => Ok(MetricDirection::HigherBetter),
        "lower_better" => Ok(MetricDirection::LowerBetter),
        other => Err(domain_err(format!(
            "line {line}: direction must be 'higher_better' or 'lower_better', got '{other}'"
        ))),
    }
}

fn parse_threshold_op(raw: &str, line: usize) -> Result<ThresholdOp, Refusal> {
    match raw {
        "at_or_better" => Ok(ThresholdOp::AtOrBetter),
        "strictly_better" => Ok(ThresholdOp::StrictlyBetter),
        other => Err(domain_err(format!(
            "line {line}: op must be 'at_or_better' or 'strictly_better', got '{other}'"
        ))),
    }
}

/// Parses a strict `fmine.scheme-exposure.v1` TOML worksheet into `(SchemeSpec, SchemeEvalInput)`.
pub fn parse_worksheet(text: &str) -> Result<(SchemeSpec, SchemeEvalInput), Refusal> {
    let doc =
        parse_subset(text).map_err(|e| input_err(format!("scheme worksheet TOML error: {e}")))?;
    enforce_zero_personal_fields(&doc)?;
    check_allowed_fields(
        doc.top.iter().map(|f| (f.line, f.key.as_str())),
        &["schema", "scheme_id", "role_reviewed_version"],
        "top level",
    )?;
    let schema = req_top_str(&doc, "schema")?;
    if schema != SCHEMA {
        return Err(input_err(format!(
            "unsupported scheme worksheet schema '{schema}' (expected '{SCHEMA}')"
        )));
    }
    let scheme_id = req_top_str(&doc, "scheme_id")?.to_string();
    let role_reviewed_version = req_top_str(&doc, "role_reviewed_version")?.to_string();

    for row in &doc.rows {
        if !matches!(row.table.as_str(), "component" | "tier" | "knot" | "branch") {
            return Err(input_err(format!(
                "line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
    }

    let mut tiers_by_comp: BTreeMap<String, Vec<StepTier>> = BTreeMap::new();
    for row in doc.rows_of("tier") {
        check_allowed_fields(
            row.fields.iter().map(|f| (f.line, f.key.as_str())),
            &["component", "clause_id", "threshold", "op", "payout_factor"],
            "[[tier]]",
        )?;
        let comp = req_row_str(row, "component")?.to_string();
        tiers_by_comp.entry(comp).or_default().push(StepTier {
            clause_id: req_row_str(row, "clause_id")?.to_string(),
            threshold: parse_exact_rat(req_row_str(row, "threshold")?, "tier.threshold")?,
            op: parse_threshold_op(req_row_str(row, "op")?, row.line)?,
            payout_factor: parse_exact_rat(
                req_row_str(row, "payout_factor")?,
                "tier.payout_factor",
            )?,
        });
    }

    let mut knots_by_comp: BTreeMap<String, Vec<LinearKnot>> = BTreeMap::new();
    for row in doc.rows_of("knot") {
        check_allowed_fields(
            row.fields.iter().map(|f| (f.line, f.key.as_str())),
            &["component", "clause_id", "metric_value", "payout_factor"],
            "[[knot]]",
        )?;
        let comp = req_row_str(row, "component")?.to_string();
        knots_by_comp.entry(comp).or_default().push(LinearKnot {
            clause_id: req_row_str(row, "clause_id")?.to_string(),
            metric_value: parse_exact_rat(req_row_str(row, "metric_value")?, "knot.metric_value")?,
            payout_factor: parse_exact_rat(
                req_row_str(row, "payout_factor")?,
                "knot.payout_factor",
            )?,
        });
    }

    let mut branches_by_component: BTreeMap<String, Vec<AdmittedMetricBranch>> = BTreeMap::new();
    for row in doc.rows_of("branch") {
        check_allowed_fields(
            row.fields.iter().map(|f| (f.line, f.key.as_str())),
            &[
                "component",
                "branch_id",
                "definition_id",
                "vintage",
                "unit",
                "lower",
                "upper",
                "source_locator",
            ],
            "[[branch]]",
        )?;
        let comp = req_row_str(row, "component")?.to_string();
        branches_by_component
            .entry(comp)
            .or_default()
            .push(AdmittedMetricBranch {
                branch_id: req_row_str(row, "branch_id")?.to_string(),
                definition_id: req_row_str(row, "definition_id")?.to_string(),
                vintage: req_row_str(row, "vintage")?.to_string(),
                unit: req_row_str(row, "unit")?.to_string(),
                lower: parse_exact_rat(req_row_str(row, "lower")?, "branch.lower")?,
                upper: parse_exact_rat(req_row_str(row, "upper")?, "branch.upper")?,
                source_locator: req_row_str(row, "source_locator")?.to_string(),
            });
    }

    let mut components = Vec::new();
    let mut comp_ids = BTreeSet::new();
    let mut fixed_comp_ids = BTreeSet::new();
    for row in doc.rows_of("component") {
        let sched_kind = req_row_str(row, "schedule")?;
        let policy_kind = req_row_str(row, "adjustment_policy")?;
        let mut allowed = vec![
            "id",
            "weight",
            "definition_id",
            "expected_vintage",
            "unit",
            "direction",
            "adjustment_policy",
            "schedule",
        ];
        match policy_kind {
            "disclosed" => allowed.extend(["policy_id", "policy_locator", "policy_sha256"]),
            "unresolved" => allowed.extend(["missing_clause", "source_locator"]),
            other => {
                return Err(domain_err(format!(
                    "line {}: adjustment_policy must be 'disclosed' or 'unresolved', got '{other}'",
                    row.line
                )));
            }
        }
        match sched_kind {
            "fixed" => allowed.extend(["clause_id", "payout_factor"]),
            "step" => allowed.extend([
                "below_first_clause_id",
                "below_first_payout",
                "floor",
                "cap",
            ]),
            "piecewise_linear" => allowed.extend([
                "below_first_clause_id",
                "below_first_payout",
                "above_last_clause_id",
                "above_last_payout",
                "floor",
                "cap",
            ]),
            other => {
                return Err(domain_err(format!(
                    "line {}: schedule must be 'fixed', 'step', or 'piecewise_linear', got '{other}'",
                    row.line
                )));
            }
        }
        check_allowed_fields(
            row.fields.iter().map(|f| (f.line, f.key.as_str())),
            &allowed,
            "[[component]]",
        )?;

        let id = req_row_str(row, "id")?.to_string();
        if !comp_ids.insert(id.clone()) {
            return Err(domain_err(format!(
                "line {}: duplicate component id '{id}'",
                row.line
            )));
        }
        if sched_kind == "fixed" {
            fixed_comp_ids.insert(id.clone());
        }
        let adjustment_policy = match policy_kind {
            "disclosed" => AdjustmentPolicy::Disclosed {
                policy_id: req_row_str(row, "policy_id")?.to_string(),
                locator: req_row_str(row, "policy_locator")?.to_string(),
                source_sha256: req_row_str(row, "policy_sha256")?.to_string(),
            },
            _ => AdjustmentPolicy::Unresolved {
                missing_clause: req_row_str(row, "missing_clause")?.to_string(),
                source_locator: req_row_str(row, "source_locator")?.to_string(),
            },
        };
        let schedule = match sched_kind {
            "fixed" => PayoutSchedule::Fixed {
                clause_id: req_row_str(row, "clause_id")?.to_string(),
                payout_factor: parse_exact_rat(
                    req_row_str(row, "payout_factor")?,
                    "component.payout_factor",
                )?,
            },
            "step" => PayoutSchedule::Step {
                below_first_clause_id: req_row_str(row, "below_first_clause_id")?.to_string(),
                below_first_payout: parse_exact_rat(
                    req_row_str(row, "below_first_payout")?,
                    "component.below_first_payout",
                )?,
                tiers: tiers_by_comp.remove(&id).unwrap_or_default(),
                floor: parse_exact_rat(req_row_str(row, "floor")?, "component.floor")?,
                cap: parse_exact_rat(req_row_str(row, "cap")?, "component.cap")?,
            },
            _ => PayoutSchedule::PiecewiseLinear {
                below_first_clause_id: req_row_str(row, "below_first_clause_id")?.to_string(),
                below_first_payout: parse_exact_rat(
                    req_row_str(row, "below_first_payout")?,
                    "component.below_first_payout",
                )?,
                above_last_clause_id: req_row_str(row, "above_last_clause_id")?.to_string(),
                above_last_payout: parse_exact_rat(
                    req_row_str(row, "above_last_payout")?,
                    "component.above_last_payout",
                )?,
                knots: knots_by_comp.remove(&id).unwrap_or_default(),
                floor: parse_exact_rat(req_row_str(row, "floor")?, "component.floor")?,
                cap: parse_exact_rat(req_row_str(row, "cap")?, "component.cap")?,
            },
        };
        components.push(SchemeComponent {
            component_id: id,
            weight: parse_exact_rat(req_row_str(row, "weight")?, "component.weight")?,
            metric: MetricRef {
                definition_id: req_row_str(row, "definition_id")?.to_string(),
                expected_vintage: req_row_str(row, "expected_vintage")?.to_string(),
                unit: req_row_str(row, "unit")?.to_string(),
                adjustment_policy,
            },
            direction: parse_direction(req_row_str(row, "direction")?, row.line)?,
            schedule,
        });
    }

    if let Some(orphan) = tiers_by_comp.keys().next() {
        return Err(domain_err(format!(
            "[[tier]] references non-step or unknown component '{orphan}'"
        )));
    }
    if let Some(orphan) = knots_by_comp.keys().next() {
        return Err(domain_err(format!(
            "[[knot]] references non-piecewise_linear or unknown component '{orphan}'"
        )));
    }
    for comp in branches_by_component.keys() {
        if !comp_ids.contains(comp) {
            return Err(domain_err(format!(
                "[[branch]] references unknown component '{comp}'"
            )));
        }
        if fixed_comp_ids.contains(comp) {
            return Err(domain_err(format!(
                "[[branch]] cannot target fixed-schedule component '{comp}'"
            )));
        }
    }

    Ok((
        SchemeSpec {
            scheme_id,
            role_reviewed_version,
            components,
        },
        SchemeEvalInput {
            branches_by_component,
        },
    ))
}

/// Verifies source bytes against `source.artifact_sha256`, parses, and evaluates the scheme.
pub fn evaluate_worksheet(text: &str, source: &SourceAnchor) -> Result<SchemeEvaluation, Refusal> {
    if source.artifact_path.trim().is_empty() || source.locator.trim().is_empty() {
        return Err(input_err("non-empty source path and locator are required"));
    }
    if source.artifact_sha256 != sha256(text.as_bytes()).0 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "source SHA-256 does not match the exact scheme worksheet bytes",
        ));
    }
    let (spec, input) = parse_worksheet(text)?;
    evaluate_scheme_exposure(&spec, &input)
}

/// Evaluates the built-in cited 2026 Circular gold AISC capture (`FACT E605–E608`, `OPEN-BULL-1`).
pub fn evaluate_public_circular_2026() -> Result<SchemeEvaluation, Refusal> {
    let spec = public_circular_2026_aisc_ambiguity_spec()?;
    evaluate_scheme_exposure(
        &spec,
        &SchemeEvalInput {
            branches_by_component: BTreeMap::new(),
        },
    )
}

fn fmt_rat(v: Rat) -> String {
    if v.den() == 1 {
        v.num().to_string()
    } else {
        format!("{}/{}", v.num(), v.den())
    }
}

fn q(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn image_set_json(img: &ImageSet) -> String {
    let pieces: Vec<String> = img
        .pieces()
        .iter()
        .map(|p| {
            format!(
                "{{\"lower\":{},\"upper\":{},\"is_point\":{}}}",
                q(&fmt_rat(p.lower)),
                q(&fmt_rat(p.upper)),
                p.is_point()
            )
        })
        .collect();
    let env = match img.envelope() {
        Some((lo, hi)) => format!("[{},{}]", q(&fmt_rat(lo)), q(&fmt_rat(hi))),
        None => "null".to_string(),
    };
    format!(
        "{{\"is_single_point\":{},\"envelope\":{env},\"pieces\":[{}]}}",
        img.is_single_point(),
        pieces.join(",")
    )
}

fn breakpoints_json(bps: &[CrossedBreakpoint]) -> String {
    let items: Vec<String> = bps
        .iter()
        .map(|b| {
            format!(
                "{{\"component_id\":{},\"branch_id\":{},\"clause_id\":{},\"threshold_value\":{}}}",
                q(&b.component_id),
                q(&b.branch_id),
                q(&b.clause_id),
                q(&fmt_rat(b.threshold_value))
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

fn branch_result_json(b: &ComponentBranchResult) -> String {
    let clauses: Vec<String> = b
        .clause_attributions
        .iter()
        .map(|c| {
            format!(
                "{{\"clause_id\":{},\"lower\":{},\"upper\":{}}}",
                q(&c.clause_id),
                q(&fmt_rat(c.piece.lower)),
                q(&fmt_rat(c.piece.upper))
            )
        })
        .collect();
    format!(
        "{{\"branch_id\":{},\"input_lower\":{},\"input_upper\":{},\"unweighted_image\":{},\"weighted_image\":{},\"crossed_breakpoints\":{},\"clause_attributions\":[{}]}}",
        q(&b.branch_id),
        q(&fmt_rat(b.input_lower)),
        q(&fmt_rat(b.input_upper)),
        image_set_json(&b.unweighted_image),
        image_set_json(&b.weighted_image),
        breakpoints_json(&b.crossed_breakpoints),
        clauses.join(",")
    )
}

fn component_json(c: &ComponentOutcome) -> String {
    match c {
        ComponentOutcome::Resolved {
            component_id,
            weight,
            branches,
        } => {
            let bs: Vec<String> = branches.iter().map(branch_result_json).collect();
            format!(
                "{{\"component_id\":{},\"status\":\"resolved\",\"weight\":{},\"branches\":[{}]}}",
                q(component_id),
                q(&fmt_rat(*weight)),
                bs.join(",")
            )
        }
        ComponentOutcome::Unresolved {
            component_id,
            weight,
            missing_clause,
            source_locator,
        } => format!(
            "{{\"component_id\":{},\"status\":\"unresolved\",\"weight\":{},\"missing_clause\":{},\"source_locator\":{}}}",
            q(component_id),
            q(&fmt_rat(*weight)),
            q(missing_clause),
            q(source_locator)
        ),
    }
}

fn combined_branch_json(cb: &CombinedBranchImage) -> String {
    let sel: Vec<String> = cb
        .branch_selection
        .iter()
        .map(|(k, v)| format!("{}:{}", q(k), q(v)))
        .collect();
    format!(
        "{{\"branch_selection\":{{{}}},\"scheme_image\":{},\"crossed_breakpoints\":{}}}",
        sel.join(","),
        image_set_json(&cb.scheme_image),
        breakpoints_json(&cb.crossed_breakpoints)
    )
}

/// Renders a deterministic JSON payload for `SchemeEvaluation` (`BD-353`).
#[must_use]
pub fn evaluation_to_json(eval: &SchemeEvaluation) -> String {
    let disposition = match eval.disposition {
        SchemeDisposition::Resolved => "resolved",
        SchemeDisposition::AmbiguityWarning => "ambiguity_warning",
    };
    let components: Vec<String> = eval.components.iter().map(component_json).collect();
    let combined: Vec<String> = eval
        .combined_branches
        .iter()
        .map(combined_branch_json)
        .collect();
    let union = eval
        .overall_union_image
        .as_ref()
        .map_or_else(|| "null".to_string(), image_set_json);
    let warnings: Vec<String> = eval.ambiguity_warnings.iter().map(|w| q(w)).collect();
    let logs: Vec<String> = eval
        .structured_logs
        .iter()
        .map(|r| {
            let interval = match (r.input_lower, r.input_upper) {
                (Some(lo), Some(hi)) => format!("[{},{}]", fmt_rat(lo), fmt_rat(hi)),
                _ => "unresolved".to_string(),
            };
            format!(
                "{{\"component\":{},\"branch\":{},\"interval\":{},\"breakpoints_crossed\":{},\"image\":{}}}",
                q(&r.component_id),
                q(&r.branch_id),
                q(&interval),
                q(&r.breakpoints_crossed.join(",")),
                q(&r.image_summary)
            )
        })
        .collect();
    format!(
        "{{\"schema\":{},\"scheme_id\":{},\"role_reviewed_version\":{},\"disposition\":{},\"digest_hex\":{},\"components\":[{}],\"combined_branches\":[{}],\"overall_union_image\":{union},\"ambiguity_warnings\":[{}],\"structured_logs\":[{}],\"no_claim\":{}}}",
        q(SCHEMA),
        q(&eval.scheme_id),
        q(&eval.role_reviewed_version),
        q(disposition),
        q(&eval.digest_hex),
        components.join(","),
        combined.join(","),
        warnings.join(","),
        logs.join(","),
        q(SCHEME_NO_CLAIM)
    )
}

fn fmt_image_human(img: &ImageSet) -> String {
    let parts: Vec<String> = img
        .pieces()
        .iter()
        .map(|p| {
            if p.is_point() {
                fmt_rat(p.lower)
            } else {
                format!("[{}, {}]", fmt_rat(p.lower), fmt_rat(p.upper))
            }
        })
        .collect();
    format!("{{{}}}", parts.join(", "))
}

fn md_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '|' => out.push_str("\\|"),
            '`' => out.push('\''),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Renders a deterministic Markdown report for `SchemeEvaluation` (`BD-353`).
#[must_use]
pub fn evaluation_to_markdown(eval: &SchemeEvaluation) -> String {
    let disposition = match eval.disposition {
        SchemeDisposition::Resolved => "resolved",
        SchemeDisposition::AmbiguityWarning => "ambiguity_warning",
    };
    let mut md = format!(
        "# Compensation-formula exposure (`{}`)\n\n- Role-reviewed version: `{}`\n- Disposition: `{disposition}`\n- Digest: `{}`\n",
        md_cell(&eval.scheme_id),
        md_cell(&eval.role_reviewed_version),
        eval.digest_hex
    );
    if let Some(union) = &eval.overall_union_image {
        let _ = writeln!(md, "- Overall union image: `{}`", fmt_image_human(union));
    }
    if !eval.ambiguity_warnings.is_empty() {
        md.push_str("\n## Ambiguity warnings\n\n");
        for w in &eval.ambiguity_warnings {
            let _ = writeln!(md, "- {}", md_cell(w));
        }
    }
    md.push_str("\n| Component | Weight | Status | Detail |\n|---|---:|---|---|\n");
    for c in &eval.components {
        match c {
            ComponentOutcome::Resolved {
                component_id,
                weight,
                branches,
            } => {
                let summary: Vec<String> = branches
                    .iter()
                    .map(|b| format!("{} -> {}", b.branch_id, fmt_image_human(&b.weighted_image)))
                    .collect();
                let _ = writeln!(
                    md,
                    "| {} | {} | resolved | {} |",
                    md_cell(component_id),
                    fmt_rat(*weight),
                    md_cell(&summary.join("; "))
                );
            }
            ComponentOutcome::Unresolved {
                component_id,
                weight,
                missing_clause,
                source_locator,
            } => {
                let _ = writeln!(
                    md,
                    "| {} | {} | unresolved | {} ({}) |",
                    md_cell(component_id),
                    fmt_rat(*weight),
                    md_cell(missing_clause),
                    md_cell(source_locator)
                );
            }
        }
    }
    let _ = writeln!(md, "\n{SCHEME_NO_CLAIM}");
    md
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const BS_COD_02_TOML: &str = r#"
schema = "fmine.scheme-exposure.v1"
scheme_id = "synth.bs_cod_02@v1"
role_reviewed_version = "committee-review-2026-v1"

[[component]]
id = "fixed_other"
weight = "3/4"
definition_id = "scorecard.fixed_other"
expected_vintage = "FY2025"
unit = "factor"
direction = "higher_better"
adjustment_policy = "disclosed"
policy_id = "pol.fixed"
policy_locator = "synth:clause-1"
policy_sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
schedule = "fixed"
clause_id = "clause_fixed_075"
payout_factor = "1"

[[component]]
id = "aisc_step"
weight = "1/4"
definition_id = "gold.aisc.usd_per_oz"
expected_vintage = "FY2025"
unit = "USD/oz"
direction = "lower_better"
adjustment_policy = "disclosed"
policy_id = "pol.wgc"
policy_locator = "synth:clause-2"
policy_sha256 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
schedule = "step"
below_first_clause_id = "aisc_miss"
below_first_payout = "0"
floor = "0"
cap = "1"

[[tier]]
component = "aisc_step"
clause_id = "aisc_hit_1500"
threshold = "1500"
op = "at_or_better"
payout_factor = "1"

[[branch]]
component = "aisc_step"
branch_id = "wgc_rounded"
definition_id = "gold.aisc.usd_per_oz"
vintage = "FY2025"
unit = "USD/oz"
lower = "1499.5"
upper = "1500.5"
source_locator = "synth:cell-G22"
"#;

    #[test]
    fn worksheet_reproduces_bs_cod_02_two_point_set_and_rejects_personal_data_fields() {
        let anchor = SourceAnchor::new(
            "synth_bs_cod_02.toml",
            sha256(BS_COD_02_TOML.as_bytes()).0,
            "worksheet",
        );
        let eval = evaluate_worksheet(BS_COD_02_TOML, &anchor).expect("evaluates");
        assert_eq!(eval.disposition, SchemeDisposition::Resolved);
        let union = eval.overall_union_image.as_ref().unwrap();
        assert_eq!(union.pieces().len(), 2);
        assert_eq!(union.pieces()[0].lower, Rat::new(3, 4).unwrap());
        assert_eq!(union.pieces()[0].upper, Rat::new(3, 4).unwrap());
        assert_eq!(union.pieces()[1].lower, Rat::from_integer(1));
        assert_eq!(union.pieces()[1].upper, Rat::from_integer(1));
        let json = evaluation_to_json(&eval);
        assert!(json.contains("\"disposition\":\"resolved\""));
        assert!(json.contains("\"lower\":\"3/4\",\"upper\":\"3/4\",\"is_point\":true"));
        assert!(json.contains("\"lower\":\"1\",\"upper\":\"1\",\"is_point\":true"));
        let md = evaluation_to_markdown(&eval);
        assert!(md.contains("{3/4, 1}"));

        // Personal-data key refused with FMINE-REF-303.
        let bad_pii = format!("{BS_COD_02_TOML}\nexecutive_name = \"Jane Doe\"\n");
        let bad_anchor =
            SourceAnchor::new("bad_pii.toml", sha256(bad_pii.as_bytes()).0, "worksheet");
        let err = evaluate_worksheet(&bad_pii, &bad_anchor).expect_err("personal key must refuse");
        assert_eq!(err.code, RefusalCode::Residency303.as_str());

        // Built-in 2026 Circular capture emits AmbiguityWarning citing E608.
        let pub_eval = evaluate_public_circular_2026().expect("circular capture");
        assert_eq!(pub_eval.disposition, SchemeDisposition::AmbiguityWarning);
        assert!(pub_eval.overall_union_image.is_none());
        let pub_json = evaluation_to_json(&pub_eval);
        assert!(pub_json.contains("\"disposition\":\"ambiguity_warning\""));
        assert!(pub_json.contains("E608"));
    }
}
