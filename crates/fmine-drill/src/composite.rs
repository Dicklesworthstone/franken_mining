//! Length- or mass-weighted compositing within domains (`BD-166`, plan §12.2, PO-CORE-2).
//! Determinism: BitwisePortable (IEEE-754 addition, multiplication and division with compensated sums).
//!
//! Each domain run along the hole is cut into composites of the rule's length, starting at the run's top, so no
//! composite crosses a domain boundary. The piece left at the bottom of a run is handled as the rule declares:
//! kept, merged into the composite above, dropped (and reported), or spread by cutting the run into equal
//! composites. A composite takes every input that overlaps it, through the overlap join, in proportion to the
//! core they share:
//!
//! - an intensive quantity (grade) is the weighted mean, by shared length or by the shared part of each input's
//!   mass ([`Weighting`]);
//! - an extensive quantity (contained metal, mass) is summed, each input contributing its shared fraction;
//! - a non-additive quantity is refused (`FMINE-REF-103`, `INV-014`).
//!
//! Core with no input is not zero grade: a composite reports how much of it was sampled, and a composite with no
//! sampled core has no value. A censored input contributes its bounds (below detection `[0, limit]`, above the
//! upper limit `[limit, 1]`), so a composite's value is a pair of bounds and no value is substituted for a
//! censored one (guard G-CENS).
//!
//! Every set is checked for conservation (PO-CORE-2). Σ weight × value over the composites, the dropped ones
//! included, must equal the same sum over the in-domain part of the inputs, computed separately from the
//! input-to-domain join, to 1e-12 relative. Otherwise the set is refused (`FMINE-REF-101`).
//!
//! [`sample_inputs`] builds one hole's inputs from its logged intervals, its samples and their results.

use std::collections::{BTreeMap, BTreeSet};

use fmine_array::col::{ColumnarIntervalChunk, IntervalRow, QualifierBits};
use fmine_claim::{AdditivityClass, SpatialSupport};
use fmine_units::{Mass, Qty};

use crate::desurvey::Trace;
use crate::join::{Span, overlaps, self_overlaps};
use crate::records::{AssayResult, AssayValue, DrillError, Interval, Sample};
use crate::{CompositeValue, CompositeWeight, DryBulkDensity, RelativeError};

/// Largest relative difference allowed between the input and composite totals (PO-CORE-2).
pub const CONSERVATION_TOLERANCE: f64 = 1e-12;

/// A value known to lie in `[lo, hi]`; `lo == hi` for a measured value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Lower bound.
    pub lo: Qty<CompositeValue>,
    /// Upper bound.
    pub hi: Qty<CompositeValue>,
}

impl Bounds {
    /// The bounds of an assay value, as a mass fraction.
    #[must_use]
    pub const fn of(value: &AssayValue) -> Self {
        match *value {
            AssayValue::Measured { mass_fraction } => Self {
                lo: Qty::new(mass_fraction.value()),
                hi: Qty::new(mass_fraction.value()),
            },
            AssayValue::BelowDetection { limit } => Self {
                lo: Qty::new(0.0),
                hi: Qty::new(limit.value()),
            },
            AssayValue::AboveUpper { limit } => Self {
                lo: Qty::new(limit.value()),
                hi: Qty::new(1.0),
            },
        }
    }
}

/// One input along the hole: an assayed sample or a finer composite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// The core it covers.
    pub span: Span,
    /// Its value.
    pub value: Bounds,
    /// Its dry mass, kg; needed for mass weighting.
    pub mass_kg: Option<Qty<Mass>>,
}

/// A domain run along the hole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain {
    /// Domain code.
    pub code: String,
    /// The run.
    pub span: Span,
}

/// How an intensive value is weighted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weighting {
    /// By the core length each input shares with the composite.
    Length,
    /// By the part of each input's mass in the shared core, taken as spread evenly along the input.
    Mass,
}

/// What happens to the piece left at the bottom of a domain run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Residual {
    /// It is a composite of its own, shorter than the rest.
    Keep,
    /// Shorter than `min_mm`, it joins the composite above it; it is kept when there is none.
    MergeBelow {
        /// Shortest piece kept alone, mm.
        min_mm: u64,
    },
    /// Shorter than `min_mm`, it is dropped and reported in [`CompositeSet::dropped`].
    DropBelow {
        /// Shortest piece kept, mm.
        min_mm: u64,
    },
    /// The run is cut into the whole number of equal composites closest to the rule's length.
    Distribute,
}

/// A compositing rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Composite length, mm.
    pub length_mm: u64,
    /// Weighting of an intensive value.
    pub weighting: Weighting,
    /// Handling of the residual piece.
    pub residual: Residual,
    /// The quantity's additivity.
    pub additivity: AdditivityClass,
    /// The inputs' support: core samples or finer composites.
    pub input_support: SpatialSupport,
}

/// One composite.
#[derive(Clone, Debug, PartialEq)]
pub struct Composite {
    /// Its domain.
    pub domain: String,
    /// Its span.
    pub span: Span,
    /// Core in it that has an input, mm.
    pub sampled_mm: u64,
    /// The weight its value rests on: sampled length (mm) or sampled mass (kg) for an intensive value, sampled
    /// length (mm) for an extensive one.
    pub weight: Qty<CompositeWeight>,
    /// Its value; none when no core in it was sampled.
    pub value: Option<Bounds>,
    /// Its support.
    pub support: SpatialSupport,
    /// The inputs it takes, by index.
    pub inputs: Vec<usize>,
}

/// The conservation check of a set (PO-CORE-2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conservation {
    /// Σ weight × value over the in-domain inputs, lower and upper bounds.
    pub inputs: Bounds,
    /// The same over the composites, dropped ones included.
    pub composites: Bounds,
    /// The larger relative difference of the two.
    pub relative_error: Qty<RelativeError>,
}

/// The composites of one hole.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositeSet {
    /// The composites, by depth.
    pub composites: Vec<Composite>,
    /// Residual pieces dropped under [`Residual::DropBelow`], by depth.
    pub dropped: Vec<Composite>,
    /// Its conservation check.
    pub conservation: Conservation,
}

/// Neumaier compensated sum.
#[derive(Clone, Copy, Default)]
struct Sum {
    total: f64,
    carry: f64,
}

impl Sum {
    fn add(&mut self, x: f64) {
        let t = self.total + x;
        if self.total.abs() >= x.abs() {
            self.carry += (self.total - t) + x;
        } else {
            self.carry += (x - t) + self.total;
        }
        self.total = t;
    }

    fn value(self) -> f64 {
        self.total + self.carry
    }
}

#[allow(clippy::cast_precision_loss)]
fn mm(v: u64) -> f64 {
    v as f64
}

fn check_rule(rule: &Rule) -> Result<(), DrillError> {
    if rule.length_mm == 0 {
        return Err(DrillError::invalid(
            "composite.length_mm",
            "a composite length is positive",
        ));
    }
    match rule.additivity {
        AdditivityClass::NonAdditive => {
            return Err(DrillError::NonAdditive {
                detail: "a non-additive quantity has no composite value (INV-014)".to_string(),
            });
        }
        AdditivityClass::ExtensiveAdditive | AdditivityClass::IntensiveWeighted => {}
    }
    match rule.input_support {
        SpatialSupport::PointCore | SpatialSupport::Composite { .. } => Ok(()),
        other => Err(DrillError::SupportMismatch {
            detail: format!(
                "downhole composites are made from core samples or composites, not {other:?}"
            ),
        }),
    }
}

fn check_inputs(inputs: &[Input], rule: &Rule) -> Result<(), DrillError> {
    let spans: Vec<Span> = inputs.iter().map(|i| i.span).collect();
    if let Some(o) = self_overlaps(&spans)?.first() {
        return Err(DrillError::invalid(
            "composite.inputs",
            format!(
                "inputs {} and {} both cover {} to {} mm; one value per core",
                o.left, o.right, o.span.from_mm, o.span.to_mm
            ),
        ));
    }
    for (i, input) in inputs.iter().enumerate() {
        let (lo, hi) = (input.value.lo.value(), input.value.hi.value());
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return Err(DrillError::invalid(
                "composite.inputs",
                format!("input {i} has bounds [{lo}, {hi}]; finite bounds with lo <= hi"),
            ));
        }
        if rule.weighting == Weighting::Mass
            && rule.additivity == AdditivityClass::IntensiveWeighted
            && !input
                .mass_kg
                .is_some_and(|m| m.value().is_finite() && m.value() > 0.0)
        {
            return Err(DrillError::invalid(
                "composite.inputs",
                format!("input {i} has no positive mass; mass weighting needs every input's mass"),
            ));
        }
    }
    Ok(())
}

/// The composites of one domain run, with whether each is dropped.
fn pieces(run: Span, rule: &Rule) -> Vec<(Span, bool)> {
    let (from, len, step) = (run.from_mm, run.length_mm(), rule.length_mm);
    let span = |a: u64, b: u64| Span {
        from_mm: a,
        to_mm: b,
    };
    if rule.residual == Residual::Distribute {
        let n = ((len + step / 2) / step).max(1);
        let cut = |i: u64| {
            let offset = (u128::from(i) * u128::from(len) + u128::from(n) / 2) / u128::from(n);
            from + u64::try_from(offset).unwrap_or(len)
        };
        return (0..n).map(|i| (span(cut(i), cut(i + 1)), false)).collect();
    }
    let whole = len / step;
    let rest = len % step;
    let mut out: Vec<(Span, bool)> = (0..whole)
        .map(|i| (span(from + i * step, from + (i + 1) * step), false))
        .collect();
    if rest > 0 {
        let tail = span(from + whole * step, run.to_mm);
        match rule.residual {
            Residual::MergeBelow { min_mm } if rest < min_mm => match out.last_mut() {
                Some((last, _)) => last.to_mm = run.to_mm,
                None => out.push((tail, false)),
            },
            Residual::DropBelow { min_mm } if rest < min_mm => out.push((tail, true)),
            _ => out.push((tail, false)),
        }
    }
    out
}

/// The weight and the bounds-times-weight an input adds for `shared` core of it.
fn share(input: &Input, shared: Span, rule: &Rule) -> (f64, f64, f64) {
    let fraction = mm(shared.length_mm()) / mm(input.span.length_mm());
    let (lo, hi) = (input.value.lo.value(), input.value.hi.value());
    match rule.additivity {
        AdditivityClass::IntensiveWeighted => {
            let w = match rule.weighting {
                Weighting::Length => mm(shared.length_mm()),
                Weighting::Mass => input.mass_kg.map_or(0.0, Qty::value) * fraction,
            };
            (w, w * lo, w * hi)
        }
        AdditivityClass::ExtensiveAdditive | AdditivityClass::NonAdditive => {
            (mm(shared.length_mm()), lo * fraction, hi * fraction)
        }
    }
}

fn relative(a: f64, b: f64) -> f64 {
    let scale = a.abs().max(b.abs());
    if scale == 0.0 {
        0.0
    } else {
        (a - b).abs() / scale
    }
}

/// One hole's inputs for `analyte`, from the hole's logged intervals, its samples and their results.
///
/// A sample taken from core gives one input: its span runs from the top of its first interval to the bottom of its
/// last, its value is the bounds of its one result for `analyte` ([`Bounds::of`], so a censored result stays a pair
/// of bounds), and its mass is its dry mass. A sample with no result for `analyte` gives none: that core is
/// unsampled, not zero. Inserted QC material, taken from no interval, gives none either, and results for other
/// analytes are ignored. The inputs come in depth order.
///
/// # Errors
/// [`DrillError::Invalid`] for a sample taken from an interval that is not among `intervals` or is on another hole,
/// or from intervals that leave a gap; a result for a sample not among `samples`; a sample with two results for
/// `analyte` (a repeat or a re-assay, where the caller chooses the one that stands); and two samples of the same
/// core (a field duplicate is QC, not an input).
pub fn sample_inputs(
    hole: &str,
    intervals: &[Interval],
    samples: &[Sample],
    results: &[AssayResult],
    analyte: &str,
) -> Result<Vec<Input>, DrillError> {
    let logged: BTreeMap<&str, &Interval> = intervals
        .iter()
        .map(|i| (i.interval_id.as_str(), i))
        .collect();
    let taken: BTreeSet<&str> = samples.iter().map(|s| s.sample_id.as_str()).collect();
    let mut values: BTreeMap<&str, Bounds> = BTreeMap::new();
    for r in results.iter().filter(|r| r.analyte == analyte) {
        if !taken.contains(r.sample_id.as_str()) {
            return Err(DrillError::invalid(
                "composite.results",
                format!(
                    "result '{}' is for sample '{}', which is not among hole '{hole}''s samples",
                    r.result_id, r.sample_id
                ),
            ));
        }
        if values
            .insert(r.sample_id.as_str(), Bounds::of(&r.value))
            .is_some()
        {
            return Err(DrillError::invalid(
                "composite.results",
                format!(
                    "sample '{}' has two {analyte} results; choose the one that stands",
                    r.sample_id
                ),
            ));
        }
    }
    let mut out: Vec<(Span, &str, Input)> = Vec::with_capacity(values.len());
    for s in samples.iter().filter(|s| !s.interval_ids.is_empty()) {
        let mut spans = Vec::with_capacity(s.interval_ids.len());
        for id in &s.interval_ids {
            let Some(iv) = logged.get(id.as_str()) else {
                return Err(DrillError::invalid(
                    "composite.samples",
                    format!(
                        "sample '{}' is taken from interval '{id}', which is not among hole '{hole}''s intervals",
                        s.sample_id
                    ),
                ));
            };
            if iv.hole_id != hole {
                return Err(DrillError::invalid(
                    "composite.samples",
                    format!(
                        "sample '{}' is taken from interval '{id}' on hole '{}', not '{hole}'",
                        s.sample_id, iv.hole_id
                    ),
                ));
            }
            spans.push(Span::of(iv));
        }
        spans.sort_unstable();
        if let Some(w) = spans.windows(2).find(|w| w[1].from_mm != w[0].to_mm) {
            return Err(DrillError::invalid(
                "composite.samples",
                format!(
                    "sample '{}' leaves {} to {} mm between its intervals; a sample is one run of core",
                    s.sample_id, w[0].to_mm, w[1].from_mm
                ),
            ));
        }
        let Some(&value) = values.get(s.sample_id.as_str()) else {
            continue;
        };
        let span = Span {
            from_mm: spans[0].from_mm,
            to_mm: spans[spans.len() - 1].to_mm,
        };
        out.push((
            span,
            s.sample_id.as_str(),
            Input {
                span,
                value,
                mass_kg: s.mass_g.map(|g| Qty::new(g.value() / 1000.0)),
            },
        ));
    }
    out.sort_by_key(|&(span, id, _)| (span, id));
    let spans: Vec<Span> = out.iter().map(|&(span, _, _)| span).collect();
    if let Some(o) = self_overlaps(&spans)?.first() {
        return Err(DrillError::invalid(
            "composite.samples",
            format!(
                "samples '{}' and '{}' both cover {} to {} mm; one value per core (a field duplicate is QC, not \
                 an input)",
                out[o.left].1, out[o.right].1, o.span.from_mm, o.span.to_mm
            ),
        ));
    }
    Ok(out.into_iter().map(|(_, _, input)| input).collect())
}

/// Composite `inputs` along one hole within `domains` under `rule`.
///
/// # Errors
/// - [`DrillError::Invalid`]: a zero composite length; domains or inputs that overlap each other or do not end
///   past where they start; bounds that are not finite or not ordered; an input without a positive mass under
///   mass weighting; a composite longer than `u32::MAX` mm.
/// - [`DrillError::NonAdditive`]: a non-additive quantity.
/// - [`DrillError::SupportMismatch`]: inputs that are neither core samples nor composites.
/// - [`DrillError::Conservation`]: the composites do not conserve the inputs to [`CONSERVATION_TOLERANCE`].
pub fn composite(
    domains: &[Domain],
    inputs: &[Input],
    rule: &Rule,
) -> Result<CompositeSet, DrillError> {
    check_rule(rule)?;
    let runs: Vec<Span> = domains.iter().map(|d| d.span).collect();
    if let Some(o) = self_overlaps(&runs)?.first() {
        return Err(DrillError::invalid(
            "composite.domains",
            format!(
                "domains '{}' and '{}' both cover {} to {} mm",
                domains[o.left].code, domains[o.right].code, o.span.from_mm, o.span.to_mm
            ),
        ));
    }
    check_inputs(inputs, rule)?;

    let mut order: Vec<usize> = (0..domains.len()).collect();
    order.sort_by_key(|&d| domains[d].span);
    let mut cut: Vec<(usize, Span, bool)> = Vec::new();
    for d in order {
        cut.extend(
            pieces(domains[d].span, rule)
                .into_iter()
                .map(|(s, drop)| (d, s, drop)),
        );
    }
    let spans: Vec<Span> = cut.iter().map(|&(_, s, _)| s).collect();
    let input_spans: Vec<Span> = inputs.iter().map(|i| i.span).collect();

    let mut built: Vec<(Composite, bool)> = Vec::with_capacity(cut.len());
    for &(d, span, drop) in &cut {
        let support = SpatialSupport::Composite {
            length_mm: u32::try_from(span.length_mm()).map_err(|_| {
                DrillError::invalid("composite.length_mm", "a composite longer than u32::MAX mm")
            })?,
        };
        built.push((
            Composite {
                domain: domains[d].code.clone(),
                span,
                sampled_mm: 0,
                weight: Qty::new(0.0),
                value: None,
                support,
                inputs: Vec::new(),
            },
            drop,
        ));
    }
    let mut sums = vec![(Sum::default(), Sum::default(), Sum::default()); built.len()];
    for o in overlaps(&spans, &input_spans)? {
        let (w, lo, hi) = share(&inputs[o.right], o.span, rule);
        let (c, _) = &mut built[o.left];
        c.sampled_mm += o.span.length_mm();
        c.inputs.push(o.right);
        let s = &mut sums[o.left];
        s.0.add(w);
        s.1.add(lo);
        s.2.add(hi);
    }
    let mut out_lo = Sum::default();
    let mut out_hi = Sum::default();
    for ((c, _), (w, lo, hi)) in built.iter_mut().zip(&sums) {
        let weight = w.value();
        c.weight = Qty::new(weight);
        if c.inputs.is_empty() {
            continue;
        }
        let value = match rule.additivity {
            AdditivityClass::IntensiveWeighted => Bounds {
                lo: Qty::new(lo.value() / weight),
                hi: Qty::new(hi.value() / weight),
            },
            AdditivityClass::ExtensiveAdditive | AdditivityClass::NonAdditive => Bounds {
                lo: Qty::new(lo.value()),
                hi: Qty::new(hi.value()),
            },
        };
        let k = match rule.additivity {
            AdditivityClass::IntensiveWeighted => weight,
            AdditivityClass::ExtensiveAdditive | AdditivityClass::NonAdditive => 1.0,
        };
        out_lo.add(k * value.lo.value());
        out_hi.add(k * value.hi.value());
        c.value = Some(value);
    }

    // The inputs' in-domain totals, from the input-to-domain join rather than from the composites.
    let mut in_lo = Sum::default();
    let mut in_hi = Sum::default();
    for o in overlaps(&runs, &input_spans)? {
        let (_, lo, hi) = share(&inputs[o.right], o.span, rule);
        in_lo.add(lo);
        in_hi.add(hi);
    }
    let rel_err =
        relative(in_lo.value(), out_lo.value()).max(relative(in_hi.value(), out_hi.value()));
    let conservation = Conservation {
        inputs: Bounds {
            lo: Qty::new(in_lo.value()),
            hi: Qty::new(in_hi.value()),
        },
        composites: Bounds {
            lo: Qty::new(out_lo.value()),
            hi: Qty::new(out_hi.value()),
        },
        relative_error: Qty::new(rel_err),
    };
    if rel_err.is_nan() || rel_err > CONSERVATION_TOLERANCE {
        return Err(DrillError::Conservation {
            detail: format!(
                "inputs total [{}, {}], composites [{}, {}]: relative error {:e}",
                conservation.inputs.lo.value(),
                conservation.inputs.hi.value(),
                conservation.composites.lo.value(),
                conservation.composites.hi.value(),
                rel_err
            ),
        });
    }
    let (dropped, kept): (Vec<_>, Vec<_>) = built.into_iter().partition(|(_, drop)| *drop);
    Ok(CompositeSet {
        composites: kept.into_iter().map(|(c, _)| c).collect(),
        dropped: dropped.into_iter().map(|(c, _)| c).collect(),
        conservation,
    })
}

/// One hole's assay inputs prepared for `FMT-COL-1` columnar storage (`BD-310`, plan §29.4).
#[derive(Clone, Copy, Debug)]
pub struct ColumnarHoleInput<'a> {
    /// Drillhole identifier (non-empty, `<= 128` UTF-8 bytes, unique across the chunk).
    pub hole_id: &'a str,
    /// Non-overlapping downhole inputs for one measurand, sorted by depth (`from_mm >= prev_to_mm`).
    pub inputs: &'a [Input],
    /// Positive finite dry bulk density in `t/m³` for this hole's rows.
    pub dry_density: Qty<DryBulkDensity>,
    /// Optional desurveyed trace whose 3D interval midpoints populate the chunk's `ChunkZoneMap`.
    pub trace: Option<&'a Trace>,
    /// Whether rows on this hole carry the `CommittedFlagged` QA/QC bit.
    pub committed_flagged: bool,
}

/// Export multi-hole `CELL-DRILL` inputs into a 64-byte-aligned `FMT-COL-1` chunk (`BD-310`, plan §29.4).
///
/// Censored [`Bounds`] (`lo < hi`) are never substituted with a point value (`G-CENS`): below-detection
/// intervals (`lo == 0`, `hi > 0`) carry `QualifierBits::BELOW_DL` with their upper limit, above-upper
/// intervals (`lo > 0`, `hi == 1`) carry `QualifierBits::ABOVE_UL` with their lower cap, and any other
/// non-degenerate interval carries `QualifierBits::BELOW_DL` so `ColumnarIntervalChunk::composite_chunk_into`
/// refuses point compositing on censored rows.
pub fn to_columnar_chunk(
    holes: &[ColumnarHoleInput<'_>],
    measurand_id: u16,
) -> Result<ColumnarIntervalChunk, DrillError> {
    let total_rows: usize = holes.iter().map(|h| h.inputs.len()).sum();
    let mut chunk = ColumnarIntervalChunk::with_capacity(total_rows, holes.len());
    let mut seen_holes = BTreeSet::new();

    for hole in holes {
        if !seen_holes.insert(hole.hole_id) {
            return Err(DrillError::invalid(
                "composite.columnar.hole_id",
                format!("duplicate hole '{}' in columnar chunk export", hole.hole_id),
            ));
        }
        if let Some(trace) = hole.trace
            && trace.hole_id() != hole.hole_id
        {
            return Err(DrillError::invalid(
                "composite.columnar.trace",
                format!(
                    "trace for hole '{}' does not match columnar input hole '{}'",
                    trace.hole_id(),
                    hole.hole_id
                ),
            ));
        }
        for (idx, input) in hole.inputs.iter().enumerate() {
            let from_mm = i32::try_from(input.span.from_mm).map_err(|_| {
                DrillError::invalid(
                    "composite.columnar.from_mm",
                    format!(
                        "hole '{}' row {idx} from_mm {} exceeds FMT-COL-1 i32 range",
                        hole.hole_id, input.span.from_mm
                    ),
                )
            })?;
            let to_mm = i32::try_from(input.span.to_mm).map_err(|_| {
                DrillError::invalid(
                    "composite.columnar.to_mm",
                    format!(
                        "hole '{}' row {idx} to_mm {} exceeds FMT-COL-1 i32 range",
                        hole.hole_id, input.span.to_mm
                    ),
                )
            })?;
            if to_mm <= from_mm {
                return Err(DrillError::invalid(
                    "composite.columnar.span",
                    format!(
                        "hole '{}' row {idx} has to_mm {to_mm} <= from_mm {from_mm}",
                        hole.hole_id
                    ),
                ));
            }
            let (lo, hi) = (input.value.lo.value(), input.value.hi.value());
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return Err(DrillError::invalid(
                    "composite.columnar.bounds",
                    format!(
                        "hole '{}' row {idx} has invalid bounds [{lo}, {hi}]",
                        hole.hole_id
                    ),
                ));
            }
            let (value, mut qualifiers) = if lo == hi {
                (lo, QualifierBits::NONE)
            } else if lo == 0.0 && hi > 0.0 {
                (hi, QualifierBits::BELOW_DL)
            } else if lo > 0.0 && hi == 1.0 {
                (lo, QualifierBits::ABOVE_UL)
            } else {
                (hi, QualifierBits::BELOW_DL)
            };
            if hole.committed_flagged {
                qualifiers = qualifiers.union(QualifierBits::COMMITTED_FLAGGED);
            }
            let xyz = hole.trace.map(|t| {
                let mid_mm = input.span.from_mm + (input.span.to_mm - input.span.from_mm) / 2;
                let pt = t.at(mid_mm).point;
                [
                    pt.easting_m.value(),
                    pt.northing_m.value(),
                    pt.elevation_m.value(),
                ]
            });
            chunk
                .push(IntervalRow {
                    hole_id: hole.hole_id,
                    from_mm,
                    to_mm,
                    measurand_id,
                    qualifiers,
                    valid: true,
                    value,
                    dry_density_t_m3: hole.dry_density.value(),
                    error_variance: 0.0,
                    xyz,
                })
                .map_err(|err| DrillError::invalid("composite.columnar", err.to_string()))?;
        }
    }
    Ok(chunk)
}
