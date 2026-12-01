//! Source-bound policy declarations for the finite-SMU coverage decision bridge.
//! Determinism: Exact

use fmine_claim::UuTerm;
use fmine_core::{anchor::SourceAnchor, hash::sha256};
use fmine_decide::bounds::Interval;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_units::ExactQty;

pub(super) const SCHEMA: &str = "fmine.coverage-bounds.v1";

pub(super) struct Policy {
    pub model_key: String,
    pub question: String,
    pub coverage_id: String,
    pub coverage_revision: String,
    pub route: String,
    pub metal: String,
    pub transfer_basis: String,
    pub additivity_basis: String,
    pub untested_bound_basis: String,
    pub untested_recovery: Interval,
    pub threshold: ExactQty,
    pub interactions: Vec<String>,
    pub unknown: UuTerm,
    pub anchors: Vec<SourceAnchor>,
}

fn bad(line: usize, why: impl AsRef<str>) -> Refusal {
    Refusal::new(
        RefusalCode::InputMissingOrUnreadable506,
        format!("coverage decision worksheet line {line}: {}", why.as_ref()),
    )
}

fn clean(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn fields<'a, const N: usize>(
    input: &'a [TomlField],
    names: [&str; N],
    line: usize,
) -> Result<[&'a str; N], Refusal> {
    if input.len() != N {
        return Err(bad(
            line,
            format!("expected exactly these fields: {}", names.join(", ")),
        ));
    }
    for field in input {
        if !names.contains(&field.key.as_str()) {
            return Err(bad(field.line, format!("unsupported field {}", field.key)));
        }
    }
    let mut result = [""; N];
    for (i, name) in names.iter().enumerate() {
        let field = input
            .iter()
            .find(|field| field.key == *name)
            .ok_or_else(|| bad(line, format!("missing {name}")))?;
        let TomlValue::Str(value) = &field.value else {
            return Err(bad(field.line, format!("{name} must be quoted")));
        };
        if !clean(value) {
            return Err(bad(
                field.line,
                format!("{name} must be nonempty trimmed text"),
            ));
        }
        result[i] = value;
    }
    Ok(result)
}

fn quantity(token: &str) -> Result<ExactQty, Refusal> {
    let invalid = || bad(1, format!("expected an exact decimal or fraction: {token}"));
    let integer = |value: &str| {
        let digits = value.strip_prefix('-').unwrap_or(value);
        !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
    };
    if let Some((n, d)) = token.split_once('/') {
        if !integer(n) || d.is_empty() || !d.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid());
        }
        let denominator = d.parse::<i128>().map_err(|_| invalid())?;
        if denominator <= 0 {
            return Err(invalid());
        }
        return ExactQty::new(n.parse().map_err(|_| invalid())?, denominator)
            .map_err(|_| invalid());
    }
    let digits = token.strip_prefix('-').unwrap_or(token);
    let valid = match digits.split_once('.') {
        Some((whole, fraction)) => {
            !whole.is_empty()
                && !fraction.is_empty()
                && whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|c| c.is_ascii_digit())
        }
        None => integer(token),
    };
    if !valid {
        return Err(invalid());
    }
    ExactQty::from_decimal_str(token).map_err(|_| invalid())
}

pub(super) fn parse(text: &str, source: &SourceAnchor) -> Result<Policy, Refusal> {
    if source.artifact_sha256 != sha256(text.as_bytes()).0 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "coverage decision source digest differs from the supplied bytes",
        ));
    }
    if !clean(&source.artifact_path) || !clean(&source.locator) {
        return Err(bad(1, "source path and locator must be named"));
    }
    let doc = parse_subset(text).map_err(|error| bad(error.line, error.reason))?;
    let [
        schema,
        key,
        question,
        coverage_id,
        coverage_revision,
        route,
        metal,
        transfer_basis,
        additivity_basis,
        untested_bound_basis,
        lower,
        upper,
        threshold,
    ] = fields(
        &doc.top,
        [
            "schema",
            "model_key",
            "question",
            "coverage_id",
            "coverage_revision",
            "route",
            "metal",
            "transfer_basis",
            "additivity_basis",
            "untested_bound_basis",
            "untested_lower",
            "untested_upper",
            "threshold",
        ],
        1,
    )?;
    if schema != SCHEMA {
        return Err(bad(1, format!("schema must be {SCHEMA}")));
    }
    let mut unknown = None;
    let mut interactions = Vec::new();
    for row in &doc.rows {
        match row.table.as_str() {
            "uu" if unknown.is_none() => {
                let [id, description, trigger, downside] = fields(
                    &row.fields,
                    ["id", "description", "trigger", "downside_usd_m"],
                    row.line,
                )?;
                let exposure: f64 = downside
                    .parse()
                    .map_err(|_| bad(row.line, "invalid UU exposure"))?;
                if !exposure.is_finite() || exposure <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::UnbudgetedUnknowns204,
                        "coverage decision requires a positive finite UU downside exposure",
                    ));
                }
                unknown = Some(UuTerm {
                    scenario_id: id.into(),
                    description: description.into(),
                    trigger_indicator: trigger.into(),
                    downside_exposure_usd_m: exposure,
                });
            }
            "interaction" if interactions.len() < 32 => {
                let [kind] = fields(&row.fields, ["kind"], row.line)?;
                interactions.push(kind.into());
            }
            _ => {
                return Err(bad(
                    row.line,
                    format!("unsupported or duplicate table {}", row.table),
                ));
            }
        }
    }
    let unknown = unknown.ok_or_else(|| {
        Refusal::new(
            RefusalCode::UnbudgetedUnknowns204,
            "coverage decision requires one explicit untested-ore UU scenario",
        )
    })?;
    let mut anchors = vec![source.clone()];
    for field in doc
        .top
        .iter()
        .chain(doc.rows.iter().flat_map(|row| &row.fields))
    {
        if let TomlValue::Str(value) = &field.value {
            anchors.push(SourceAnchor::new(
                &source.artifact_path,
                source.artifact_sha256,
                format!(
                    "{}; line {}; {} = {}",
                    source.locator, field.line, field.key, value
                ),
            ));
        }
    }
    Ok(Policy {
        model_key: key.into(),
        question: question.into(),
        coverage_id: coverage_id.into(),
        coverage_revision: coverage_revision.into(),
        route: route.into(),
        metal: metal.into(),
        transfer_basis: transfer_basis.into(),
        additivity_basis: additivity_basis.into(),
        untested_bound_basis: untested_bound_basis.into(),
        untested_recovery: Interval {
            lower: quantity(lower)?,
            upper: quantity(upper)?,
        },
        threshold: quantity(threshold)?,
        interactions,
        unknown,
        anchors,
    })
}
