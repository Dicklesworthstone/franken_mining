//! Source-bound PDF sums, cost rates, contained metal and reserve roll-forwards (BD-340.S5, BD-331.S7).
//!
//! The caller verifies registered document bytes and reader agreement. This pure adapter rechecks the
//! admitted rows against those declarations, preserves each filing vintage, and delegates every arithmetic
//! verdict to the checked exact solver. It never creates a reserve classification or chooses a corrected value.
//! Determinism: DeterministicPerIsa (table checks are exact; optional cutoffs inherit a float solver cross-check).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_core::hash::sha256;
use fmine_numerics::exact_feas::{self as xf, Rat};
use fmine_registry::metrics::{MetricDefinition, MetricFamily, MetricRegistry};
use fmine_registry::sources::{DocumentRow, is_date};
use fmine_registry::table_identities::{
    ContainedMetal, IdentityKind, TableIdentity, TableIdentityRegistry, TermRole,
};
use fmine_registry::transcriptions::{Accepted, Token, parse_token_for_unit};
use fmine_units::{TROY_OZ_TO_GRAMS_DEN, TROY_OZ_TO_GRAMS_NUM};

pub mod cost_bridge;
pub mod quarter;

pub const SCHEMA: &str = "fmine.pdf-table-check.v1";
pub const NO_CLAIM: &str = "Checks the declared identities of registered issuer assertions under stated rounding and membership assumptions. It does not verify the truth of the issuer's figures, establish complete reserve coverage, select a true vintage, classify a reserve, or supply a corrected published value. Document-byte authentication and independent reader agreement are caller obligations.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCell {
    pub cell: xf::Cell,
    pub source: Accepted,
    pub document: DocumentRow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityRefusal {
    pub identity: String,
    pub doc: String,
    pub reason: String,
    /// Available candidate readings, retained even when their labels or multiplicity prevent binding.
    pub evidence: Vec<Accepted>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentCheck {
    pub component: xf::Component,
    pub rules: xf::Rules,
    pub certificate_digest: Option<String>,
    pub blame: Option<xf::BlameOutcome>,
    /// Counterfactuals for signed movements in linear sums and balances. Each point satisfies
    /// the entire component with that one printed value negated under the original rounding rules.
    pub movement_sign_flips: Vec<MovementSignFlip>,
    /// A sign trial can narrow one printed gap and widen another. Its joint conflict
    /// certificate applies to the trial alone and can never support a correction.
    pub movement_sign_conflicts: Vec<MovementSignConflict>,
    /// Ranges satisfying every declared identity and printed box in a feasible component. These are
    /// mathematical possibilities, not issuer assertions; correction-set ranges appear in `blame` instead.
    pub implied: Vec<(String, Result<xf::Interval, String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementSignFlip {
    pub locator: String,
    pub hypothetical_printed: Rat,
    pub witness: BTreeMap<String, Rat>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementSignConflict {
    pub locator: String,
    pub hypothetical_printed: Rat,
    /// Signed member sum minus total in the declared unit, before and after negation.
    pub gaps: BTreeMap<String, (Rat, Rat)>,
    pub certificate: xf::Certificate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableReport {
    pub issuer: String,
    pub definitions: Vec<TableIdentity>,
    /// Exact registered definitions selected by replacement identities, retained in the report digest.
    pub metric_definitions: Vec<MetricDefinition>,
    pub cells: Vec<SourceCell>,
    pub components: Vec<ComponentCheck>,
    pub refused: Vec<IdentityRefusal>,
    pub cutoffs: crate::cutoff::source::SourceReport,
}

pub(crate) fn convention(name: &str) -> xf::Convention {
    match name {
        "half_up" => xf::Convention::HalfUp,
        "half_down" => xf::Convention::HalfDown,
        "half_even" => xf::Convention::HalfEven,
        "truncate" => xf::Convention::Truncate,
        // Registry validation, performed at this boundary, admits only these five names.
        _ => xf::Convention::Closed,
    }
}

fn construction(name: &str) -> xf::Construction {
    if name == "component_sum" {
        xf::Construction::ComponentSum
    } else {
        xf::Construction::RoundedOnce
    }
}

fn reading_key(a: &Accepted) -> (&str, &str, &str, &str, &str, &str) {
    (
        &a.quantity,
        &a.token,
        &a.unit,
        &a.basis,
        &a.period,
        &a.doc_sha256,
    )
}

pub(crate) fn canonical_readings(readings: &mut [Accepted]) {
    let value_key = |a: &Accepted| match a.value {
        Token::Point(d) => (0_u8, d.mantissa, d.scale, 0, 0),
        Token::Range(lo, hi) => (1, lo.mantissa, lo.scale, hi.mantissa, hi.scale),
        Token::AtMost(d) => (2, d.mantissa, d.scale, 0, 0),
        Token::AtLeast(d) => (3, d.mantissa, d.scale, 0, 0),
    };
    for reading in readings.iter_mut() {
        reading.readers.sort();
    }
    readings.sort_by(|a, b| {
        (&a.locator, reading_key(a), value_key(a), &a.readers).cmp(&(
            &b.locator,
            reading_key(b),
            value_key(b),
            &b.readers,
        ))
    });
}

fn selected_readings(identity: &TableIdentity, readings: &[Accepted]) -> Vec<Accepted> {
    let mut selected: Vec<_> = readings
        .iter()
        .filter(|a| {
            a.locator.doc == identity.doc
                && (a.quantity == identity.total
                    || identity.terms.iter().any(|t| t.quantity == a.quantity))
        })
        .cloned()
        .collect();
    canonical_readings(&mut selected);
    selected
}

/// Shared source boundary for arithmetic and typed issuer reserve assertions. Bytes are checked by callers.
pub(crate) fn bind_reading(
    doc: &str,
    quantity: &str,
    period: &str,
    unit: &str,
    basis: &str,
    readings: &[Accepted],
    document: &DocumentRow,
) -> Result<SourceCell, String> {
    let matches: Vec<_> = readings
        .iter()
        .filter(|a| a.locator.doc == doc && a.quantity == quantity && a.period == period)
        .collect();
    let a = match matches.as_slice() {
        [a] => *a,
        [] => {
            return Err(format!(
                "no agreed reading for quantity {quantity} in {period}"
            ));
        }
        _ => {
            return Err(format!(
                "quantity {quantity} in {period} has multiple candidate readings"
            ));
        }
    };
    let refuse = |why: &str| format!("{}: {why}", a.locator);
    if readings
        .iter()
        .filter(|other| other.locator == a.locator)
        .count()
        != 1
    {
        return Err(refuse("locator appears more than once"));
    }
    // The solver keys cells by citation. Check uniqueness at that boundary as well as in the
    // structured locators so the solver never merges distinct operands.
    let rendered = a.locator.to_string();
    if readings
        .iter()
        .filter(|other| other.locator.to_string() == rendered)
        .count()
        != 1
    {
        return Err(refuse(
            "ambiguous rendered locator from distinct source labels",
        ));
    }
    if a.unit != unit || a.basis != basis {
        return Err(refuse(
            "unit or basis differs from the explicit declaration",
        ));
    }
    if a.doc_sha256 != document.sha256
        || document.sha256.len() != 64
        || !document
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !is_date(&document.published_at)
        || document.kind.trim().is_empty()
        || document.published_at_basis.trim().is_empty()
        || a.locator.page == 0
        || a.locator.page > document.pages
        || [&a.locator.table, &a.locator.row, &a.locator.col]
            .iter()
            .any(|s| s.trim().is_empty())
    {
        return Err(refuse(
            "source locator, publication metadata or registered digest is invalid",
        ));
    }
    let readers: BTreeSet<_> = a.readers.iter().collect();
    if readers.len() < 2
        || readers.len() != a.readers.len()
        || readers.iter().any(|r| {
            r.is_empty()
                || !r.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
    {
        return Err(refuse(
            "at least two distinct reader role identities are required",
        ));
    }
    if parse_token_for_unit(&a.token, unit).as_ref() != Ok(&a.value) {
        return Err(refuse("printed token and exact admitted value disagree"));
    }
    let Token::Point(decimal) = a.value else {
        return Err(refuse(
            "a table cell must be a printed point, not a guidance range",
        ));
    };
    let den = 10_i128
        .checked_pow(decimal.scale)
        .ok_or_else(|| refuse("printed precision overflow"))?;
    let printed = Rat::new(decimal.mantissa, den).map_err(|_| refuse("printed value overflow"))?;
    let step = Rat::new(1, den).map_err(|_| refuse("printed precision overflow"))?;
    let mut source = a.clone();
    source.readers.sort();
    Ok(SourceCell {
        cell: xf::Cell {
            locator: a.locator.to_string(),
            sha256: a.doc_sha256.clone(),
            token: a.token.clone(),
            printed,
            step,
            scope: xf::Scope::Pdf,
        },
        source,
        document: document.clone(),
    })
}

fn contained_grade_factor(metal: ContainedMetal) -> (i128, i128) {
    match metal {
        ContainedMetal::Gold => (TROY_OZ_TO_GRAMS_NUM, TROY_OZ_TO_GRAMS_DEN),
        ContainedMetal::Copper => (100, 1),
    }
}

fn bind_contained_metal(
    definition: &TableIdentity,
    metal: ContainedMetal,
    sources: &[SourceCell],
) -> Result<xf::IdentityKind, String> {
    let operand = |role| {
        definition
            .terms
            .iter()
            .zip(&sources[1..])
            .find(|(term, _)| term.role == role)
            .map(|(_, source)| &source.cell)
            .ok_or_else(|| format!("missing {}", role.as_str()))
    };
    let grade = operand(TermRole::Grade)?;
    let tonnage = operand(TermRole::Tonnage)?;
    let contained = &sources[0].cell;
    let rule = convention(&definition.convention);
    let bounds = |cell: &xf::Cell| {
        cell.step
            .checked_div(Rat::from_integer(2))
            .map_err(|e| e.to_string())
            .and_then(|half| {
                rule.interval(cell.printed, half)
                    .map_err(|e| format!("{}: printed interval unavailable: {e:?}", cell.locator))
            })
    };
    if bounds(tonnage)?.lo.signum() <= 0 {
        return Err(format!(
            "{}: dry tonnage interval must be strictly positive",
            tonnage.locator
        ));
    }
    let grade_bounds = bounds(grade)?;
    for (cell, interval) in [(grade, grade_bounds), (contained, bounds(contained)?)] {
        if interval.lo.signum() < 0 {
            return Err(format!(
                "{}: printed interval must be nonnegative",
                cell.locator
            ));
        }
    }
    let (grade_max, unit) = match metal {
        ContainedMetal::Gold => (1_000_000, "g/t"),
        ContainedMetal::Copper => (100, "percent"),
    };
    if grade_bounds
        .hi
        .checked_cmp(Rat::from_integer(grade_max))
        .map_err(|e| e.to_string())?
        .is_gt()
    {
        return Err(format!(
            "{}: grade interval may not exceed {grade_max} {unit}",
            grade.locator
        ));
    }
    let (num, den) = contained_grade_factor(metal);
    // DESIGN. With positive dry tonnage and an unshared grade cell, the existing
    // isolated-rate linearization exactly bounds the product. Metal and tonnage
    // stay in the same joint component as any sums that use them.
    Ok(xf::IdentityKind::Ratio {
        rate: grade.locator.clone(),
        num: contained.locator.clone(),
        den: tonnage.locator.clone(),
        factor: Rat::new(num, den).map_err(|e| e.to_string())?,
    })
}

fn bind(
    definition: &TableIdentity,
    readings: &[Accepted],
    documents: &[DocumentRow],
) -> Result<(xf::Identity, Vec<SourceCell>), String> {
    let cost_rate = definition.kind.cost_rate();
    let contained_metal = definition.kind.contained_metal();
    let document = documents
        .iter()
        .find(|d| d.file == definition.doc)
        .ok_or_else(|| "document is not registered".to_string())?;
    let total = bind_reading(
        &definition.doc,
        &definition.total,
        &definition.total_period,
        &definition.unit,
        &definition.basis,
        readings,
        document,
    )?;
    let mut sources = vec![total];
    let mut terms = Vec::new();
    let ex_ad_basis = format!("{}_ex_ad", definition.basis);
    for term in &definition.terms {
        let unit = match (
            &definition.replacement,
            cost_rate,
            contained_metal,
            term.role,
        ) {
            (Some(r), _, _, TermRole::Numerator) => r.numerator_unit.as_str(),
            (Some(r), _, _, TermRole::Denominator) => r.denominator_unit.as_str(),
            (_, Some(r), _, TermRole::Numerator) => r.numerator_unit,
            (_, Some(r), _, TermRole::Denominator) => r.denominator_unit,
            (_, _, Some(metal), TermRole::Grade) => metal.grade_unit(),
            (_, _, Some(_), TermRole::Tonnage) => ContainedMetal::TONNAGE_UNIT,
            _ => &definition.unit,
        };
        let basis = if term.role == TermRole::MoveExAd {
            &ex_ad_basis
        } else {
            &definition.basis
        };
        let source = bind_reading(
            &definition.doc,
            &term.quantity,
            &term.period,
            unit,
            basis,
            readings,
            document,
        )?;
        terms.push((term, source.cell.locator.clone()));
        sources.push(source);
    }
    let total = &sources[0].cell.locator;
    let identity = match definition.kind {
        IdentityKind::Sum => xf::Identity {
            id: definition.id.clone(),
            family: definition.family.clone(),
            closure: xf::Closure::Definitional,
            kind: xf::IdentityKind::Sum {
                total: total.clone(),
                lines: terms.iter().map(|(_, loc)| loc.clone()).collect(),
                signs: terms.iter().map(|(term, _)| term.sign).collect(),
            },
        },
        IdentityKind::RollForward => {
            let opening = terms
                .iter()
                .find(|(t, _)| t.role == TermRole::Opening)
                .ok_or_else(|| "roll-forward has no opening".to_string())?;
            let moves: Vec<_> = terms
                .iter()
                .filter(|(t, _)| t.role.is_movement())
                .map(|(t, loc)| (loc.as_str(), t.sign))
                .collect();
            xf::Identity::roll_forward(
                &definition.id,
                &definition.family,
                &opening.1,
                &moves,
                total,
            )
        }
        IdentityKind::GoldContainedFromGrade | IdentityKind::CopperContainedFromGrade => {
            xf::Identity {
                id: definition.id.clone(),
                family: definition.family.clone(),
                closure: xf::Closure::Definitional,
                kind: bind_contained_metal(
                    definition,
                    contained_metal.ok_or("missing contained metal scale")?,
                    &sources,
                )?,
            }
        }
        IdentityKind::ReserveReplacement
        | IdentityKind::GoldCostPerSoldOunce
        | IdentityKind::CopperCostPerSoldPound => {
            let factor = match cost_rate {
                Some(rate) => rate.factor,
                None => {
                    definition
                        .replacement
                        .as_ref()
                        .ok_or("missing replacement metadata")?
                        .factor
                }
            };
            let numerator = terms
                .iter()
                .find(|(t, _)| t.role == TermRole::Numerator)
                .ok_or("missing numerator")?;
            let denominator = terms
                .iter()
                .find(|(t, _)| t.role == TermRole::Denominator)
                .ok_or("missing denominator")?;
            let cell = sources
                .iter()
                .find(|s| s.cell.locator == denominator.1)
                .ok_or("missing denominator source")?;
            let half = cell
                .cell
                .step
                .checked_div(Rat::from_integer(2))
                .map_err(|e| e.to_string())?;
            let bounds = convention(&definition.convention)
                .interval(cell.cell.printed, half)
                .map_err(|e| format!("denominator rounding interval unavailable: {e:?}"))?;
            let minimum = if denominator.0.sign == 1 {
                bounds.lo
            } else {
                bounds.hi.checked_neg().map_err(|e| e.to_string())?
            };
            if minimum.signum() <= 0 {
                return Err(if cost_rate.is_some() {
                    "sold-metal denominator rounding interval must be strictly positive and bounded away from zero"
                } else {
                    "signed depletion denominator rounding interval must be strictly positive and bounded away from zero"
                }.into());
            }
            xf::Identity {
                id: definition.id.clone(),
                family: definition.family.clone(),
                closure: xf::Closure::Definitional,
                kind: xf::IdentityKind::Ratio {
                    rate: total.clone(),
                    num: numerator.1.clone(),
                    den: denominator.1.clone(),
                    factor: Rat::from_integer(
                        i128::from(factor)
                            * i128::from(numerator.0.sign)
                            * i128::from(denominator.0.sign),
                    ),
                },
            }
        }
    };
    Ok((identity, sources))
}

// DESIGN (BD-070). Use the solver's signed rows, including repeated locators. Only
// report opposing effects if every affected gap can be computed exactly.
fn opposing_gaps(
    printed: &BTreeMap<&str, Rat>,
    identities: &[xf::Identity],
    locator: &str,
) -> Option<BTreeMap<String, (Rat, Rat)>> {
    let magnitude = |x: Rat| {
        if x.signum() < 0 {
            x.checked_neg().ok()
        } else {
            Some(x)
        }
    };
    let mut gaps = BTreeMap::new();
    let (mut narrower, mut wider) = (false, false);
    for identity in identities {
        let row = identity.row().ok()?;
        let Some(coefficient) = row.coefficients.get(locator) else {
            continue;
        };
        let mut gap = row.rhs.checked_neg().ok()?;
        for (key, factor) in &row.coefficients {
            let term = factor.checked_mul(*printed.get(key.as_str())?).ok()?;
            gap = gap.checked_add(term).ok()?;
        }
        let term = coefficient.checked_mul(*printed.get(locator)?).ok()?;
        let trial = gap.checked_sub(term).ok()?.checked_sub(term).ok()?;
        let change = magnitude(trial)?.checked_cmp(magnitude(gap)?).ok()?;
        narrower |= change.is_lt();
        wider |= change.is_gt();
        gaps.insert(identity.id.clone(), (gap, trial));
    }
    (narrower && wider).then_some(gaps)
}

fn movement_sign_trials(
    cells: &[xf::Cell],
    identities: &[xf::Identity],
    rules: &xf::Rules,
    movements: &BTreeSet<String>,
) -> (Vec<MovementSignFlip>, Vec<MovementSignConflict>) {
    // Physical bounds on cost rates and grades are validated at binding. This diagnostic
    // is solely for additive balances, on which signed movements have their declared meaning.
    if identities
        .iter()
        .any(|id| !matches!(id.kind, xf::IdentityKind::Sum { .. }))
    {
        return (Vec::new(), Vec::new());
    }
    let printed = cells
        .iter()
        .map(|c| (c.locator.as_str(), c.printed))
        .collect();
    let mut flips = Vec::new();
    let mut conflicts = Vec::new();
    let mut trial = cells.to_vec();
    for (index, cell) in cells.iter().enumerate() {
        if !movements.contains(&cell.locator) || cell.printed.signum() == 0 {
            continue;
        }
        let Ok(negated) = cell.printed.checked_neg() else {
            continue;
        };
        trial[index].printed = negated;
        if let Ok(components) = xf::solve(&trial, identities, rules)
            && let [component] = components.as_slice()
        {
            match &component.outcome {
                xf::Outcome::Feasible { witness }
                    if xf::check_witness(&trial, identities, rules, witness).is_ok() =>
                {
                    flips.push(MovementSignFlip {
                        locator: cell.locator.clone(),
                        hypothetical_printed: negated,
                        witness: witness.clone(),
                    });
                }
                xf::Outcome::Infeasible { certificate } => {
                    if let Some(gaps) = opposing_gaps(&printed, identities, &cell.locator)
                        && xf::check_certificate(&trial, identities, rules, certificate).is_ok()
                    {
                        conflicts.push(MovementSignConflict {
                            locator: cell.locator.clone(),
                            hypothetical_printed: negated,
                            gaps,
                            certificate: certificate.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        trial[index].printed = cell.printed;
    }
    (flips, conflicts)
}

/// Checks every complete declared identity, retaining refusals in the declared denominator. Shared cells
/// within a document are solved jointly. Distinct documents remain distinct vintages; there is no precedence
/// rule or implicit cross-vintage equality. Caller-authenticated bytes are required for a source-backed use.
#[must_use]
pub fn assess(
    registry: &TableIdentityRegistry,
    readings: &[Accepted],
    documents: &[DocumentRow],
) -> TableReport {
    assess_inner(registry, readings, documents, None)
}

/// Also authenticates each declared replacement definition against the supplied metric registry.
/// The caller still verifies document bytes and reader agreement. No GEO conversion is performed.
#[must_use]
pub fn assess_with_metrics(
    registry: &TableIdentityRegistry,
    readings: &[Accepted],
    documents: &[DocumentRow],
    metrics: &MetricRegistry,
) -> TableReport {
    assess_inner(registry, readings, documents, Some(metrics))
}

fn assess_inner(
    registry: &TableIdentityRegistry,
    readings: &[Accepted],
    documents: &[DocumentRow],
    metrics: Option<&MetricRegistry>,
) -> TableReport {
    let mut definitions = registry.identities.clone();
    definitions.sort_by(|a, b| a.id.cmp(&b.id));
    for definition in &mut definitions {
        definition
            .terms
            .sort_by(|a, b| (&a.quantity, &a.period).cmp(&(&b.quantity, &b.period)));
    }
    let mut report = TableReport {
        issuer: registry.issuer.clone(),
        definitions,
        metric_definitions: Vec::new(),
        cells: Vec::new(),
        components: Vec::new(),
        refused: Vec::new(),
        cutoffs: crate::cutoff::source::assess(&registry.cutoffs, readings, documents),
    };
    if let Err(error) = registry.validate(documents) {
        report.cutoffs.refuse_all(&error.to_string());
        report.refused.push(IdentityRefusal {
            identity: "registry".into(),
            doc: String::new(),
            reason: error.to_string(),
            evidence: Vec::new(),
        });
        return report;
    }
    let mut bound_rows = Vec::new();
    let mut stocks = BTreeMap::new();
    let mut group = BTreeMap::new();
    let mut movements = BTreeSet::new();
    for definition in &report.definitions {
        group.insert(&definition.doc, &definition.doc);
        let bound = (|| {
            if let Some(replacement) = &definition.replacement {
                let selected: Vec<_> = metrics
                    .into_iter()
                    .flat_map(|m| &m.definitions)
                    .filter(|d| d.id == replacement.definition)
                    .collect();
                let [metric] = selected.as_slice() else {
                    return Err(format!(
                        "replacement requires exactly one registered metric definition {}",
                        replacement.definition
                    ));
                };
                if metric.family != MetricFamily::ReserveReplacement
                    || metric.unit != "percent"
                    || metric.formula.trim().is_empty()
                    || metric.source.trim().is_empty()
                    || metric.evidence.trim().is_empty()
                {
                    return Err("replacement definition must be a cited reserve_replacement percentage definition".into());
                }
                if !report.metric_definitions.iter().any(|d| d.id == metric.id) {
                    report.metric_definitions.push((*metric).clone());
                }
            }
            bind(definition, readings, documents)
        })();
        match bound {
            Ok((identity, sources)) => {
                if definition.kind == IdentityKind::RollForward {
                    for (term, source) in definition.terms.iter().zip(&sources[1..]) {
                        let locator = source.cell.locator.clone();
                        if term.role == TermRole::Opening {
                            let close = sources[0].cell.locator.clone();
                            stocks.insert(&definition.id, (&definition.doc, locator, close));
                        } else if term.role.is_movement() {
                            movements.insert(locator);
                        }
                    }
                }
                bound_rows.push((&definition.doc, identity, sources));
            }
            Err(reason) => report.refused.push(IdentityRefusal {
                identity: definition.id.clone(),
                doc: definition.doc.clone(),
                reason,
                evidence: selected_readings(definition, readings),
            }),
        }
    }
    report.metric_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    // DESIGN. Keep both source variables and both rounding boxes. Join only explicitly linked
    // filings, then let the solver partition by shared cells, including the extra equality.
    for d in &report.definitions {
        let Some(prior) = &d.opening_from else {
            continue;
        };
        let id = format!("{}:opening", d.id);
        let (Some((doc, _, a)), Some((_, b, _))) = (stocks.get(prior), stocks.get(&d.id)) else {
            report.refused.push(IdentityRefusal {
                identity: id,
                doc: d.doc.clone(),
                reason: format!("continuity requires both {} and {} to bind", prior, d.id),
                evidence: selected_readings(d, readings),
            });
            continue;
        };
        let (from, to) = (group[&d.doc], group[*doc]);
        for key in group.values_mut().filter(|key| **key == from) {
            *key = to;
        }
        let equality = xf::Identity {
            id,
            family: d.family.clone(),
            closure: xf::Closure::Definitional,
            kind: xf::IdentityKind::Equal {
                a: a.clone(),
                b: b.clone(),
            },
        };
        bound_rows.push((&d.doc, equality, Vec::new()));
    }
    let mut groups = BTreeMap::new();
    for (doc, identity, sources) in bound_rows {
        groups
            .entry(group[doc])
            .or_insert_with(Vec::new)
            .push((doc, identity, sources));
    }
    for (doc, bound) in groups {
        let definitions: Vec<_> = report
            .definitions
            .iter()
            .filter(|d| group[&d.doc] == doc)
            .collect();
        let Some(first) = definitions.first() else {
            continue;
        };
        let mut rules = xf::Rules::new(convention(&first.convention));
        for definition in &definitions {
            rules = rules.with(&definition.family, construction(&definition.construction));
        }
        let mut sources = BTreeMap::new();
        let (origins, identities): (Vec<_>, Vec<_>) = bound
            .into_iter()
            .map(|(doc, id, cells)| {
                sources.extend(cells.into_iter().map(|s| (s.cell.locator.clone(), s)));
                (doc, id)
            })
            .unzip();
        let cells: Vec<_> = sources.values().map(|s| s.cell.clone()).collect();
        report.cells.extend(sources.into_values());
        let components = match xf::solve(&cells, &identities, &rules) {
            Ok(components) => components,
            Err(error) => {
                for (source_doc, identity) in origins.into_iter().zip(identities) {
                    report.refused.push(IdentityRefusal {
                        identity: identity.id,
                        doc: source_doc.clone(),
                        reason: error.to_string(),
                        evidence: Vec::new(),
                    });
                }
                continue;
            }
        };
        for mut component in components {
            let component_cells: Vec<_> = cells
                .iter()
                .filter(|c| component.cells.contains(&c.locator))
                .cloned()
                .collect();
            let component_ids: Vec<_> = identities
                .iter()
                .filter(|i| component.identities.contains(&i.id))
                .cloned()
                .collect();
            let checked = match &component.outcome {
                xf::Outcome::Feasible { witness } => {
                    xf::check_witness(&component_cells, &component_ids, &rules, witness)
                }
                xf::Outcome::Infeasible { certificate } => {
                    xf::check_certificate(&component_cells, &component_ids, &rules, certificate)
                        .map(|_| ())
                }
                _ => Ok(()),
            };
            if let Err(error) = checked {
                component.outcome = xf::Outcome::Indeterminate {
                    reason: format!("certificate check failed: {}", error.0),
                };
            }
            let certificate_digest = if let xf::Outcome::Infeasible { certificate } =
                &component.outcome
            {
                match xf::certificate_digest(&component_cells, &component_ids, &rules, certificate)
                {
                    Ok(digest) => Some(digest),
                    Err(error) => {
                        component.outcome = xf::Outcome::Indeterminate {
                            reason: error.to_string(),
                        };
                        None
                    }
                }
            } else {
                None
            };
            let blame = if matches!(component.outcome, xf::Outcome::Infeasible { .. }) {
                Some(match xf::blame(&component_cells, &component_ids, &rules) {
                    Ok(mut blamed) if blamed.len() == 1 => blamed.remove(0).outcome,
                    Ok(_) => xf::BlameOutcome::Indeterminate {
                        reason: "no unique component blame result".into(),
                    },
                    Err(error) => xf::BlameOutcome::Indeterminate {
                        reason: error.to_string(),
                    },
                })
            } else {
                None
            };
            let implied = if matches!(component.outcome, xf::Outcome::Feasible { .. }) {
                component
                    .cells
                    .iter()
                    .map(|loc| {
                        (
                            loc.clone(),
                            xf::implied_interval(
                                &component_cells,
                                &component_ids,
                                &rules,
                                loc,
                                false,
                            )
                            .map_err(|e| format!("{e:?}")),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let (movement_sign_flips, movement_sign_conflicts) = if certificate_digest.is_some() {
                movement_sign_trials(&component_cells, &component_ids, &rules, &movements)
            } else {
                (Vec::new(), Vec::new())
            };
            report.components.push(ComponentCheck {
                movement_sign_flips,
                movement_sign_conflicts,
                component,
                rules: rules.clone(),
                certificate_digest,
                blame,
                implied,
            });
        }
    }
    report
        .cells
        .sort_by(|a, b| a.cell.locator.cmp(&b.cell.locator));
    report
        .components
        .sort_by(|a, b| a.component.identities.cmp(&b.component.identities));
    report
        .refused
        .sort_by(|a, b| (&a.identity, &a.doc, &a.reason).cmp(&(&b.identity, &b.doc, &b.reason)));
    report
}

pub(crate) fn js(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
    )
}

pub(crate) fn rat(value: Rat) -> String {
    format!(
        "{{\"num\":\"{}\",\"den\":\"{}\"}}",
        value.num(),
        value.den()
    )
}

pub(crate) fn interval(value: &xf::Interval) -> String {
    format!(
        "{{\"lo\":{},\"hi\":{},\"lo_strict\":{},\"hi_strict\":{}}}",
        rat(value.lo),
        rat(value.hi),
        value.lo_strict,
        value.hi_strict
    )
}

pub(crate) fn accepted_json(a: &Accepted) -> String {
    let decimal = |d: fmine_registry::transcriptions::Decimal| {
        format!("{{\"mantissa\":\"{}\",\"scale\":{}}}", d.mantissa, d.scale)
    };
    let value = match a.value {
        Token::Point(d) => format!("{{\"kind\":\"point\",\"value\":{}}}", decimal(d)),
        Token::Range(lo, hi) => format!(
            "{{\"kind\":\"range\",\"lo\":{},\"hi\":{}}}",
            decimal(lo),
            decimal(hi)
        ),
        Token::AtMost(d) => format!("{{\"kind\":\"at_most\",\"upper\":{}}}", decimal(d)),
        Token::AtLeast(d) => format!("{{\"kind\":\"at_least\",\"lower\":{}}}", decimal(d)),
    };
    format!(
        "{{\"locator\":{},\"doc\":{},\"page\":{},\"table\":{},\"row\":{},\"col\":{},\"sha256\":{},\"token\":{},\"admitted_value\":{value},\"quantity\":{},\"unit\":{},\"basis\":{},\"period\":{},\"readers\":{}}}",
        js(&a.locator.to_string()),
        js(&a.locator.doc),
        a.locator.page,
        js(&a.locator.table),
        js(&a.locator.row),
        js(&a.locator.col),
        js(&a.doc_sha256),
        js(&a.token),
        js(&a.quantity),
        js(&a.unit),
        js(&a.basis),
        js(&a.period),
        strings(&a.readers)
    )
}

pub(crate) fn source_cell_json(s: &SourceCell) -> String {
    let d = &s.document;
    format!(
        "{{\"source\":{},\"printed\":{},\"step\":{},\"document\":{{\"file\":{},\"sha256\":{},\"kind\":{},\"published_at\":{},\"published_at_basis\":{},\"pages\":{},\"bytes\":{},\"url\":{},\"url_basis\":{}}}}}",
        accepted_json(&s.source),
        rat(s.cell.printed),
        rat(s.cell.step),
        js(&d.file),
        js(&d.sha256),
        js(&d.kind),
        js(&d.published_at),
        js(&d.published_at_basis),
        d.pages,
        d.bytes,
        js(&d.url),
        js(&d.url_basis)
    )
}

pub(crate) fn definition_json(d: &TableIdentity) -> String {
    let link = d
        .opening_from
        .as_ref()
        .map_or_else(String::new, |id| format!(",\"opening_from\":{}", js(id)));
    let replacement = d.replacement.as_ref().map_or_else(|| "null".into(), |r| format!(
        "{{\"definition\":{},\"numerator_unit\":{},\"denominator_unit\":{},\"factor\":{},\"price_deck\":{}}}",
        js(&r.definition), js(&r.numerator_unit), js(&r.denominator_unit), r.factor, js(&r.price_deck)
    ));
    let cost_rate = d.kind.cost_rate().map_or_else(String::new, |r| format!(
        ",\"cost_rate\":{{\"numerator_unit\":{},\"denominator_unit\":{},\"unit\":{},\"factor\":{},\"formula\":\"factor*cost/sold\"}}",
        js(r.numerator_unit), js(r.denominator_unit), js(r.unit), r.factor
    ));
    let contained_metal = d.kind.contained_metal().map_or_else(String::new, |metal| {
        let (num, den) = contained_grade_factor(metal);
        format!(
            ",\"contained_metal\":{{\"tonnage_unit\":{},\"grade_unit\":{},\"metal_unit\":{},\"grade_factor\":{{\"num\":\"{num}\",\"den\":\"{den}\"}},\"formula\":\"grade=grade_factor*metal/tonnage\"}}",
            js(ContainedMetal::TONNAGE_UNIT), js(metal.grade_unit()), js(metal.metal_unit())
        )
    });
    let terms = d
        .terms
        .iter()
        .map(|t| {
            format!(
                "{{\"quantity\":{},\"period\":{},\"sign\":{},\"role\":{}}}",
                js(&t.quantity),
                js(&t.period),
                t.sign,
                js(t.role.as_str())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"id\":{},\"doc\":{},\"family\":{},\"kind\":{},\"total\":{},\"total_period\":{},\"unit\":{},\"basis\":{},\"construction\":{},\"convention\":{},\"replacement\":{replacement}{cost_rate}{contained_metal}{link},\"terms\":[{}]}}",
        js(&d.id),
        js(&d.doc),
        js(&d.family),
        js(d.kind.as_str()),
        js(&d.total),
        js(&d.total_period),
        js(&d.unit),
        js(&d.basis),
        js(&d.construction),
        js(&d.convention),
        terms
    )
}

fn certificate_json(certificate: &xf::Certificate) -> String {
    match certificate {
        xf::Certificate::Residual { identity, residual } => format!(
            "{{\"kind\":\"printed_residual\",\"identity\":{},\"residual\":{}}}",
            js(identity),
            rat(*residual)
        ),
        xf::Certificate::Farkas { multipliers } => {
            let rows = multipliers
                .iter()
                .map(|(id, v)| format!("{{\"identity\":{},\"value\":{}}}", js(id), rat(*v)))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{\"kind\":\"farkas\",\"multipliers\":[{rows}]}}")
        }
    }
}

fn blame_json(blame: &xf::BlameOutcome) -> String {
    match blame {
        xf::BlameOutcome::Indeterminate { reason } => {
            format!("{{\"status\":\"indeterminate\",\"reason\":{}}}", js(reason))
        }
        xf::BlameOutcome::Blamed(blame) => {
            let label = match blame.label {
                xf::CorrectionLabel::Minimum => "minimum",
                xf::CorrectionLabel::InclusionMinimalOnly => "inclusion_minimal_only",
            };
            let conflicts = blame
                .conflicts
                .iter()
                .map(|s| {
                    format!(
                        "{{\"cells\":{},\"certificate\":{}}}",
                        strings(&s.cells),
                        certificate_json(&s.certificate)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let corrections = blame
                .corrections
                .iter()
                .map(|set| {
                    let implied = set
                        .implied
                        .iter()
                        .map(|(loc, result)| {
                            let value = match result {
                                Ok(iv) => format!("\"interval\":{}", interval(iv)),
                                Err(error) => {
                                    format!("\"unavailable\":{}", js(&format!("{error:?}")))
                                }
                            };
                            format!("{{\"locator\":{},{value}}}", js(loc))
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(
                        "{{\"cells\":{},\"implied\":[{implied}]}}",
                        strings(&set.cells)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"status\":\"blamed\",\"label\":{},\"conflicts\":[{conflicts}],\"corrections\":[{corrections}]}}",
                js(label)
            )
        }
    }
}

fn witness_entries(witness: &BTreeMap<String, Rat>) -> String {
    witness
        .iter()
        .map(|(loc, v)| format!("{{\"locator\":{},\"value\":{}}}", js(loc), rat(*v)))
        .collect::<Vec<_>>()
        .join(",")
}

impl TableReport {
    fn body(&self) -> String {
        let metric_definitions = self.metric_definitions.iter().map(|d| format!(
            "{{\"id\":{},\"family\":\"reserve_replacement\",\"unit\":{},\"formula\":{},\"source\":{},\"evidence\":{},\"credit_basis\":{},\"extends\":{},\"supersedes\":{}}}",
            js(&d.id), js(&d.unit), js(&d.formula), js(&d.source), js(&d.evidence),
            js(match d.credit_basis { fmine_registry::metrics::CreditBasis::ByProduct => "by_product", fmine_registry::metrics::CreditBasis::CoProduct => "co_product" }),
            strings(&d.extends), d.supersedes.as_ref().map_or_else(|| "null".into(), |s| js(s))
        )).collect::<Vec<_>>().join(",");
        let definitions = self
            .definitions
            .iter()
            .map(definition_json)
            .collect::<Vec<_>>()
            .join(",");
        let cells = self
            .cells
            .iter()
            .map(source_cell_json)
            .collect::<Vec<_>>()
            .join(",");
        let components = self.components.iter().map(|check| {
            let result = match &check.component.outcome {
                xf::Outcome::Feasible { witness } => {
                    let witness = witness_entries(witness);
                    format!("\"verdict\":\"feasible\",\"checked\":true,\"witness\":[{witness}]")
                }
                xf::Outcome::Infeasible { certificate } => format!("\"verdict\":\"infeasible\",\"checked\":true,\"certificate\":{}", certificate_json(certificate)),
                xf::Outcome::NotRefuted => "\"verdict\":\"not_refuted\",\"checked\":false".into(),
                xf::Outcome::Indeterminate { reason } => format!("\"verdict\":\"indeterminate\",\"checked\":false,\"reason\":{}", js(reason)),
            };
            let implied = check.implied.iter().map(|(loc, value)| {
                let result = match value { Ok(iv) => format!("\"interval\":{}", interval(iv)), Err(error) => format!("\"unavailable\":{}", js(error)) };
                format!("{{\"locator\":{},{result}}}", js(loc))
            }).collect::<Vec<_>>().join(",");
            // Preserve historical report digests when the diagnostic adds no evidence.
            let flips = if check.movement_sign_flips.is_empty() {
                String::new()
            } else {
                let entries = check.movement_sign_flips.iter().map(|flip| format!(
                    "{{\"locator\":{},\"hypothetical_printed\":{},\"checked\":true,\"witness\":[{}]}}",
                    js(&flip.locator), rat(flip.hypothetical_printed), witness_entries(&flip.witness)
                )).collect::<Vec<_>>().join(",");
                format!(",\"movement_sign_flip_witnesses\":[{entries}]")
            };
            let conflicts = if check.movement_sign_conflicts.is_empty() {
                String::new()
            } else {
                let entries = check.movement_sign_conflicts.iter().map(|trial| {
                    let gaps = trial.gaps.iter().map(|(id, (before, after))| format!(
                        "{{\"identity\":{},\"printed_gap\":{},\"hypothetical_gap\":{}}}",
                        js(id), rat(*before), rat(*after)
                    )).collect::<Vec<_>>().join(",");
                    format!("{{\"locator\":{},\"hypothetical_printed\":{},\"gaps\":[{gaps}],\"checked\":true,\"certificate\":{}}}",
                        js(&trial.locator), rat(trial.hypothetical_printed), certificate_json(&trial.certificate))
                }).collect::<Vec<_>>().join(",");
                format!(",\"movement_sign_conflicts\":[{entries}]")
            };
            format!("{{\"identities\":{},\"cells\":{},{result}{flips}{conflicts},\"certificate_digest\":{},\"blame\":{},\"implied\":[{implied}]}}",
                strings(&check.component.identities), strings(&check.component.cells), check.certificate_digest.as_ref().map_or_else(|| "null".into(), |s| js(s)),
                check.blame.as_ref().map_or_else(|| "null".into(), blame_json))
        }).collect::<Vec<_>>().join(",");
        let refused = self
            .refused
            .iter()
            .map(|r| {
                let evidence = r
                    .evidence
                    .iter()
                    .map(accepted_json)
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{\"identity\":{},\"doc\":{},\"reason\":{},\"evidence\":[{evidence}]}}",
                    js(&r.identity),
                    js(&r.doc),
                    js(&r.reason)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "\"schema\":{},\"issuer\":{},\"gate_eligible\":false,\"definitions\":[{definitions}],\"metric_definitions\":[{metric_definitions}],\"cells\":[{cells}],\"components\":[{components}],\"refused\":[{refused}],\"cutoffs\":{},\"no_claim\":{}",
            js(SCHEMA),
            js(&self.issuer),
            self.cutoffs.to_json(),
            js(NO_CLAIM)
        )
    }

    /// SHA-256 of the complete deterministic JSON body, excluding only this digest field.
    #[must_use]
    pub fn digest(&self) -> String {
        sha256(format!("{{{}}}", self.body()).as_bytes()).to_hex()
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!("{{{},\"digest\":{}}}", self.body(), js(&self.digest()))
    }
}

#[cfg(test)]
mod tests {
    include!("../../xtask/testdata/metrics_roll_forward_controls.rs");

    #[test]
    fn a_movement_sign_flip_must_reconcile_the_balance_and_the_printed_subtotal() {
        // Synthetic: the balance reads 75 = 100 - 20 - transfer, the subtotal 13 = 8 + transfer.
        // The reported transfer is (5); both identities admit +5.
        let (mut registry, mut readings) = roll_forward();
        registry.identities.push(sum(
            "movements",
            "subtotal",
            "2030FY",
            &[("transfer", "2030FY", 1), ("other", "2030FY", 1)],
        ));
        readings[3] = reading("close", "75", "2030FY");
        readings.extend([
            reading("subtotal", "13", "2030FY"),
            reading("other", "8", "2030FY"),
        ]);
        let report = assess(&registry, &readings, &[document()]);
        assert!(report.refused.is_empty());
        let component = &report.components[0];
        assert_eq!(component.component.identities, ["movements", "reserves"]);
        assert!(matches!(
            component.component.outcome,
            xf::Outcome::Infeasible { .. }
        ));
        let [flip] = component.movement_sign_flips.as_slice() else {
            panic!(
                "expected one movement sign reversal: {:?}",
                component.movement_sign_flips
            );
        };
        assert!(component.movement_sign_conflicts.is_empty());
        assert_eq!(flip.locator, readings[2].locator.to_string());
        assert_eq!(flip.hypothetical_printed, Rat::from_integer(5));
        assert_eq!(flip.witness.len(), component.component.cells.len());
        assert!(
            report
                .to_json()
                .contains("\"movement_sign_flip_witnesses\":[{")
        );
        assert!(
            report
                .cells
                .iter()
                .any(|s| s.source.token == "(5)" && s.cell.locator == flip.locator)
        );

        // A subtotal that already includes the printed (5) invalidates that counterfactual.
        readings[4] = reading("subtotal", "3", "2030FY");
        let contradicted = assess(&registry, &readings, &[document()]);
        assert_eq!(contradicted.components.len(), 1);
        assert!(matches!(
            contradicted.components[0].component.outcome,
            xf::Outcome::Infeasible { .. }
        ));
        assert!(contradicted.components[0].movement_sign_flips.is_empty());
        let [trial] = contradicted.components[0]
            .movement_sign_conflicts
            .as_slice()
        else {
            panic!("one rejected sign reversal")
        };
        let q = Rat::from_integer;
        assert_eq!(trial.locator, readings[2].locator.to_string());
        assert_eq!(trial.hypothetical_printed, q(5));
        assert_eq!(trial.gaps["reserves"], (q(10), q(0)));
        assert_eq!(trial.gaps["movements"], (q(0), q(10)));
        assert!(
            contradicted
                .to_json()
                .contains("\"movement_sign_conflicts\":[{")
        );
        assert!(
            !contradicted
                .to_json()
                .contains("movement_sign_flip_witnesses")
        );
    }
}
