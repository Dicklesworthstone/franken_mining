//! Exact piecewise compensation-formula exposure evaluator over admitted metric definitions and
//! rounding intervals (`BD-353`, plan §3, §23.6, `BS-COD-02`, `E605–E608`).
//! Determinism: Exact (pure `i128` rational endpoints, exact interval splitting, exact Minkowski
//! sum over finite unions of points and closed intervals, canonical `BTreeMap` ordering, BLAKE3
//! digests).
//!
//! **Strict data-scope invariant (no personal data):**
//! Neither specifications nor outputs carry executive names, person identifiers, salaries, grants,
//! individual achievements, or award amounts. Safety and critical-control metrics are hard
//! constraints (`G-HELM-1`) and are refused if passed into a priced payout schedule.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::Rat;

pub mod worksheet;

const ZERO: Rat = Rat::from_integer(0);
const ONE: Rat = Rat::from_integer(1);

/// Maximum components admitted in one [`SchemeSpec`].
pub const MAX_SCHEME_COMPONENTS: usize = 16;
/// Maximum breakpoints/knots admitted in one component payout schedule.
pub const MAX_SCHEDULE_BREAKPOINTS: usize = 64;
/// Maximum admitted definition branches per component.
pub const MAX_METRIC_BRANCHES: usize = 16;
/// Maximum cartesian branch combinations evaluated across components (`<= 256`).
pub const MAX_COMBINED_BRANCHES: usize = 256;

/// Mandatory non-claim & privacy scope notice attached to every scheme evaluation.
pub const SCHEME_NO_CLAIM: &str = "Exact mathematical image of a declared scheme formula over admitted metric definitions and rounding intervals. Contains no personal data, names no executive, estimates no individual award, asserts no award error, implies no issuer affiliation, and prices no safety gate (G-HELM-1). Ranges straddling thresholds are never collapsed to midpoints.";

fn domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn basis_refusal(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}

fn stale_vintage(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::StaleAnchor502, detail)
}

fn numerical(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

fn r_add(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_add(b)
        .map_err(|_| numerical("scheme exact rational addition overflow"))
}

fn r_sub(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_sub(b)
        .map_err(|_| numerical("scheme exact rational subtraction overflow"))
}

fn r_mul(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_mul(b)
        .map_err(|_| numerical("scheme exact rational multiplication overflow"))
}

fn r_div(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_div(b)
        .map_err(|_| numerical("scheme exact rational division overflow"))
}

fn r_neg(a: Rat) -> Result<Rat, Refusal> {
    a.checked_neg()
        .map_err(|_| numerical("scheme exact rational negation overflow"))
}

fn r_cmp(a: Rat, b: Rat) -> Result<Ordering, Refusal> {
    a.checked_cmp(b)
        .map_err(|_| numerical("scheme exact rational comparison overflow"))
}

fn r_min(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    Ok(if r_cmp(a, b)?.is_le() { a } else { b })
}

fn r_max(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    Ok(if r_cmp(a, b)?.is_ge() { a } else { b })
}

fn r_clamp(v: Rat, lo: Rat, hi: Rat) -> Result<Rat, Refusal> {
    r_min(r_max(v, lo)?, hi)
}

fn enc_rat(enc: &mut Encoder, v: Rat) {
    enc.put_bytes(&v.num().to_le_bytes());
    enc.put_bytes(&v.den().to_le_bytes());
}

fn fmt_rat(v: Rat) -> String {
    if v.den() == 1 {
        format!("{}", v.num())
    } else {
        format!("{}/{}", v.num(), v.den())
    }
}

fn is_valid_id(s: &str) -> bool {
    !s.trim().is_empty() && s.trim() == s && s.len() <= 128 && !s.chars().any(char::is_control)
}

fn is_safety_metric_id(definition_id: &str) -> bool {
    let lower = definition_id.to_ascii_lowercase();
    lower.contains("safety")
        || lower.contains("trifr")
        || lower.contains("ltifr")
        || lower.contains("fatality")
        || lower.contains("critical_control")
}

/// Direction of improvement for a scorecard metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricDirection {
    /// Larger metric values represent better performance (e.g. GEO, ROCE, reserve replacement).
    HigherBetter,
    /// Smaller metric values represent better performance (e.g. AISC $/oz, unit cost).
    LowerBetter,
}

impl MetricDirection {
    /// Map raw metric coordinate `x` into monotone "better is larger" coordinate `u(x)`.
    fn to_perf(self, x: Rat) -> Result<Rat, Refusal> {
        match self {
            Self::HigherBetter => Ok(x),
            Self::LowerBetter => r_neg(x),
        }
    }
}

/// Inequality semantics at a step threshold boundary (`>=` vs `>` on performance coordinate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThresholdOp {
    /// Inclusive at the threshold: `x >= t` (`HigherBetter`) or `x <= t` (`LowerBetter`).
    AtOrBetter,
    /// Strict at the threshold: `x > t` (`HigherBetter`) or `x < t` (`LowerBetter`).
    StrictlyBetter,
}

/// Adjustment policy provenance for a scheme metric (`BD-353`).
///
/// Unknown or undisclosed adjustments remain `Unresolved` and NEVER fall back to reported GAAP/non-GAAP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdjustmentPolicy {
    /// Adjustment bridge is explicitly disclosed and cited.
    Disclosed {
        policy_id: String,
        locator: String,
        source_sha256: String,
    },
    /// Adjustment bridge is undisclosed or ambiguous (e.g. `E608` FY2025 AISC `$1,637 -> $1,423`).
    Unresolved {
        missing_clause: String,
        source_locator: String,
    },
}

/// Admitted metric reference bound to a specific definition, reporting vintage, and adjustment policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricRef {
    pub definition_id: String,
    pub expected_vintage: String,
    pub unit: String,
    pub adjustment_policy: AdjustmentPolicy,
}

/// One step tier in a [`PayoutSchedule::Step`] schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepTier {
    pub clause_id: String,
    /// Threshold in the metric's native units.
    pub threshold: Rat,
    pub op: ThresholdOp,
    /// Payout factor active when this tier is reached (may be non-monotone across tiers).
    pub payout_factor: Rat,
}

/// One knot in a [`PayoutSchedule::PiecewiseLinear`] schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinearKnot {
    pub clause_id: String,
    /// Metric achievement value in native units.
    pub metric_value: Rat,
    /// Payout factor at this knot (may be non-monotone across knots).
    pub payout_factor: Rat,
}

/// Exact payout schedule for one scheme component (`BD-353`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayoutSchedule {
    /// Fixed constant component (e.g., already-fixed components contributing `0.75` in `BS-COD-02`).
    Fixed {
        clause_id: String,
        payout_factor: Rat,
    },
    /// Piecewise-constant step schedule with explicit `>=` or `>` at every threshold.
    Step {
        below_first_clause_id: String,
        below_first_payout: Rat,
        tiers: Vec<StepTier>,
        floor: Rat,
        cap: Rat,
    },
    /// Piecewise-linear schedule linearly interpolating between knots, flat beyond outermost knots,
    /// and clamped to `[floor, cap]`.
    PiecewiseLinear {
        below_first_clause_id: String,
        below_first_payout: Rat,
        above_last_clause_id: String,
        above_last_payout: Rat,
        knots: Vec<LinearKnot>,
        floor: Rat,
        cap: Rat,
    },
}

/// One component of a role-reviewed [`SchemeSpec`] (zero personal data fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeComponent {
    pub component_id: String,
    /// Exact rational component weight (`> 0`).
    pub weight: Rat,
    pub metric: MetricRef,
    pub direction: MetricDirection,
    pub schedule: PayoutSchedule,
}

/// Role-reviewed scheme formula specification (`BD-353`; contains zero person-identifying fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeSpec {
    pub scheme_id: String,
    pub role_reviewed_version: String,
    pub components: Vec<SchemeComponent>,
}

/// One admitted definition branch and its rounding-widened closed rational interval `[lower, upper]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedMetricBranch {
    pub branch_id: String,
    pub definition_id: String,
    pub vintage: String,
    pub unit: String,
    pub lower: Rat,
    pub upper: Rat,
    pub source_locator: String,
}

/// Input admitted metric intervals mapped by `component_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeEvalInput {
    /// For each non-fixed component, one or more admitted definition branches with rounding intervals.
    pub branches_by_component: BTreeMap<String, Vec<AdmittedMetricBranch>>,
}

/// One closed connected component `[lower, upper]` of an exact image set (`lower == upper` is a point).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImagePiece {
    pub lower: Rat,
    pub upper: Rat,
}

impl ImagePiece {
    /// True when this piece is a single exact point (`lower == upper`).
    #[must_use]
    pub fn is_point(self) -> bool {
        self.lower == self.upper
    }
}

/// Exact finite union of sorted, pairwise-disjoint closed intervals and discrete points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageSet {
    pieces: Vec<ImagePiece>,
}

impl ImageSet {
    /// Build a canonical sorted disjoint union from raw closed pieces.
    pub fn from_pieces(mut raw: Vec<ImagePiece>) -> Result<Self, Refusal> {
        for p in &raw {
            if r_cmp(p.lower, p.upper)?.is_gt() {
                return Err(domain("image piece has lower > upper"));
            }
        }
        // Deterministic sort by (lower, upper) using exact rational comparison.
        let mut sort_err: Option<Refusal> = None;
        raw.sort_by(|a, b| match r_cmp(a.lower, b.lower) {
            Ok(Ordering::Equal) => match r_cmp(a.upper, b.upper) {
                Ok(o) => o,
                Err(e) => {
                    sort_err = Some(e);
                    Ordering::Equal
                }
            },
            Ok(o) => o,
            Err(e) => {
                sort_err = Some(e);
                Ordering::Equal
            }
        });
        if let Some(err) = sort_err {
            return Err(err);
        }

        let mut merged: Vec<ImagePiece> = Vec::with_capacity(raw.len());
        for p in raw {
            match merged.last_mut() {
                Some(last) if r_cmp(p.lower, last.upper)?.is_le() => {
                    last.upper = r_max(last.upper, p.upper)?;
                }
                _ => merged.push(p),
            }
        }
        Ok(Self { pieces: merged })
    }

    /// Singleton point `{v}`.
    #[must_use]
    pub fn point(v: Rat) -> Self {
        Self {
            pieces: vec![ImagePiece { lower: v, upper: v }],
        }
    }

    /// Borrow the canonical disjoint sorted pieces.
    #[must_use]
    pub fn pieces(&self) -> &[ImagePiece] {
        &self.pieces
    }

    /// True if and only if the image collapses to one single exact point.
    #[must_use]
    pub fn is_single_point(&self) -> bool {
        self.pieces.len() == 1 && self.pieces[0].is_point()
    }

    /// Exact minimum and maximum values of this image set.
    #[must_use]
    pub fn envelope(&self) -> Option<(Rat, Rat)> {
        let first = self.pieces.first()?;
        let last = self.pieces.last()?;
        Some((first.lower, last.upper))
    }

    /// Scale every piece by strictly positive exact rational `weight`.
    pub fn scale_positive(&self, weight: Rat) -> Result<Self, Refusal> {
        if weight.signum() <= 0 {
            return Err(domain("component weight must be strictly positive"));
        }
        let mut out = Vec::with_capacity(self.pieces.len());
        for p in &self.pieces {
            out.push(ImagePiece {
                lower: r_mul(p.lower, weight)?,
                upper: r_mul(p.upper, weight)?,
            });
        }
        Self::from_pieces(out)
    }

    /// Exact Minkowski sum `A + B = { a + b : a in A, b in B }`.
    pub fn minkowski_add(&self, other: &Self) -> Result<Self, Refusal> {
        let mut raw = Vec::with_capacity(self.pieces.len().saturating_mul(other.pieces.len()));
        for a in &self.pieces {
            for b in &other.pieces {
                raw.push(ImagePiece {
                    lower: r_add(a.lower, b.lower)?,
                    upper: r_add(a.upper, b.upper)?,
                });
            }
        }
        Self::from_pieces(raw)
    }

    /// Exact set union `A U B`.
    pub fn union_with(&self, other: &Self) -> Result<Self, Refusal> {
        let mut raw = Vec::with_capacity(self.pieces.len() + other.pieces.len());
        raw.extend_from_slice(&self.pieces);
        raw.extend_from_slice(&other.pieces);
        Self::from_pieces(raw)
    }

    /// Exact subset predicate: every piece of `self` is contained inside some piece of `superset`.
    pub fn is_subset_of(&self, superset: &Self) -> Result<bool, Refusal> {
        for p in &self.pieces {
            let mut covered = false;
            for q in &superset.pieces {
                if r_cmp(q.lower, p.lower)?.is_le() && r_cmp(p.upper, q.upper)?.is_le() {
                    covered = true;
                    break;
                }
            }
            if !covered {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// One threshold or knot boundary straddled or touched by an admitted metric interval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossedBreakpoint {
    pub component_id: String,
    pub branch_id: String,
    pub clause_id: String,
    pub threshold_value: Rat,
}

/// Clause-attributed image piece produced for a single component branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClausePieceAttribution {
    pub clause_id: String,
    pub piece: ImagePiece,
}

/// Evaluation of one admitted definition branch for one component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentBranchResult {
    pub branch_id: String,
    pub input_lower: Rat,
    pub input_upper: Rat,
    pub unweighted_image: ImageSet,
    pub weighted_image: ImageSet,
    pub crossed_breakpoints: Vec<CrossedBreakpoint>,
    pub clause_attributions: Vec<ClausePieceAttribution>,
}

/// Outcome for one scheme component (`Resolved` vs explicit `Unresolved` ambiguity warning).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentOutcome {
    Resolved {
        component_id: String,
        weight: Rat,
        branches: Vec<ComponentBranchResult>,
    },
    Unresolved {
        component_id: String,
        weight: Rat,
        missing_clause: String,
        source_locator: String,
    },
}

/// Combined scheme index image for one specific tuple of per-component definition branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CombinedBranchImage {
    /// Map `component_id -> branch_id` identifying the exact branch tuple.
    pub branch_selection: BTreeMap<String, String>,
    pub scheme_image: ImageSet,
    pub crossed_breakpoints: Vec<CrossedBreakpoint>,
}

/// Structured audit log row (`{component, branch, interval, breakpoints_crossed, image}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeEvalLogRow {
    pub component_id: String,
    pub branch_id: String,
    pub input_lower: Option<Rat>,
    pub input_upper: Option<Rat>,
    pub breakpoints_crossed: Vec<String>,
    pub image_summary: String,
}

/// Overall disposition of the scheme evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemeDisposition {
    /// Every component resolved cleanly; `combined_branches` gives exact branch-separated images.
    Resolved,
    /// At least one component has an `Unresolved` adjustment policy; no complete scheme factor is emitted.
    AmbiguityWarning,
}

/// Complete exact compensation-formula exposure evaluation (`BD-353`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemeEvaluation {
    pub scheme_id: String,
    pub role_reviewed_version: String,
    pub disposition: SchemeDisposition,
    pub components: Vec<ComponentOutcome>,
    /// Branch-separated exact Minkowski sums (present only when `disposition == Resolved`).
    pub combined_branches: Vec<CombinedBranchImage>,
    /// Union over all `combined_branches` (never collapsed to a midpoint; empty if `AmbiguityWarning`).
    pub overall_union_image: Option<ImageSet>,
    /// Named missing clauses whenever `disposition == AmbiguityWarning`.
    pub ambiguity_warnings: Vec<String>,
    pub structured_logs: Vec<SchemeEvalLogRow>,
    pub no_claim: &'static str,
    pub digest_hex: String,
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

impl SchemeEvaluation {
    /// Render deterministic NDJSON structured log lines for audit/e2e capture (`BD-353`).
    #[must_use]
    pub fn render_logs_ndjson(&self) -> String {
        let mut out = String::new();
        for row in &self.structured_logs {
            let interval = match (row.input_lower, row.input_upper) {
                (Some(lo), Some(hi)) => format!("[{},{}]", fmt_rat(lo), fmt_rat(hi)),
                _ => "unresolved".to_string(),
            };
            let bps = row.breakpoints_crossed.join(",");
            out.push_str(&format!(
                "{{\"component\":\"{}\",\"branch\":\"{}\",\"interval\":\"{}\",\"breakpoints_crossed\":\"{}\",\"image\":\"{}\"}}\n",
                escape_json(&row.component_id),
                escape_json(&row.branch_id),
                escape_json(&interval),
                escape_json(&bps),
                escape_json(&row.image_summary)
            ));
        }
        out
    }
}

fn format_image_set(img: &ImageSet) -> String {
    let parts: Vec<String> = img
        .pieces()
        .iter()
        .map(|p| {
            if p.is_point() {
                fmt_rat(p.lower)
            } else {
                format!("[{},{}]", fmt_rat(p.lower), fmt_rat(p.upper))
            }
        })
        .collect();
    format!("{{{}}}", parts.join(", "))
}

fn validate_schedule(
    comp_id: &str,
    direction: MetricDirection,
    schedule: &PayoutSchedule,
) -> Result<(), Refusal> {
    match schedule {
        PayoutSchedule::Fixed { clause_id, .. } => {
            if !is_valid_id(clause_id) {
                return Err(domain(format!(
                    "component '{comp_id}' fixed schedule requires valid clause_id"
                )));
            }
        }
        PayoutSchedule::Step {
            below_first_clause_id,
            tiers,
            floor,
            cap,
            ..
        } => {
            if !is_valid_id(below_first_clause_id)
                || tiers.is_empty()
                || tiers.len() > MAX_SCHEDULE_BREAKPOINTS
                || r_cmp(*floor, *cap)?.is_gt()
            {
                return Err(domain(format!(
                    "component '{comp_id}' invalid step schedule tiers or floor > cap"
                )));
            }
            let mut prev_u: Option<Rat> = None;
            for tier in tiers {
                if !is_valid_id(&tier.clause_id) {
                    return Err(domain(format!(
                        "component '{comp_id}' step tier requires valid clause_id"
                    )));
                }
                let u = direction.to_perf(tier.threshold)?;
                if let Some(pu) = prev_u
                    && r_cmp(u, pu)?.is_le()
                {
                    return Err(domain(format!(
                        "component '{comp_id}' step thresholds must be strictly improving in declared direction"
                    )));
                }
                prev_u = Some(u);
            }
        }
        PayoutSchedule::PiecewiseLinear {
            below_first_clause_id,
            above_last_clause_id,
            knots,
            floor,
            cap,
            ..
        } => {
            if !is_valid_id(below_first_clause_id)
                || !is_valid_id(above_last_clause_id)
                || knots.len() < 2
                || knots.len() > MAX_SCHEDULE_BREAKPOINTS
                || r_cmp(*floor, *cap)?.is_gt()
            {
                return Err(domain(format!(
                    "component '{comp_id}' piecewise-linear schedule requires 2..={MAX_SCHEDULE_BREAKPOINTS} knots and floor <= cap"
                )));
            }
            let mut prev_u: Option<Rat> = None;
            for knot in knots {
                if !is_valid_id(&knot.clause_id) {
                    return Err(domain(format!(
                        "component '{comp_id}' linear knot requires valid clause_id"
                    )));
                }
                let u = direction.to_perf(knot.metric_value)?;
                if let Some(pu) = prev_u
                    && r_cmp(u, pu)?.is_le()
                {
                    return Err(domain(format!(
                        "component '{comp_id}' linear knots must be strictly improving in declared direction"
                    )));
                }
                prev_u = Some(u);
            }
        }
    }
    Ok(())
}

/// Evaluate exact image of one schedule over closed interval `[lo_raw, hi_raw]` in native units.
fn evaluate_schedule_interval(
    comp: &SchemeComponent,
    branch_id: &str,
    lo_raw: Rat,
    hi_raw: Rat,
) -> Result<
    (
        ImageSet,
        Vec<CrossedBreakpoint>,
        Vec<ClausePieceAttribution>,
    ),
    Refusal,
> {
    let a = match comp.direction {
        MetricDirection::HigherBetter => lo_raw,
        MetricDirection::LowerBetter => r_neg(hi_raw)?,
    };
    let b = match comp.direction {
        MetricDirection::HigherBetter => hi_raw,
        MetricDirection::LowerBetter => r_neg(lo_raw)?,
    };
    let mut crossed = Vec::new();
    let mut attrs = Vec::new();

    match &comp.schedule {
        PayoutSchedule::Fixed {
            clause_id,
            payout_factor,
        } => {
            let p = ImagePiece {
                lower: *payout_factor,
                upper: *payout_factor,
            };
            attrs.push(ClausePieceAttribution {
                clause_id: clause_id.clone(),
                piece: p,
            });
            Ok((ImageSet::point(*payout_factor), crossed, attrs))
        }
        PayoutSchedule::Step {
            below_first_clause_id,
            below_first_payout,
            tiers,
            floor,
            cap,
        } => {
            // Partition (-inf, +inf) into m + 1 disjoint half-open/closed intervals determined by
            // each tier's (u_i, op_i):
            //   Region 0: below tier 0 (x < u_0 if AtOrBetter; x <= u_0 if StrictlyBetter)
            //   Region i+1 (0 <= i < m): between tier i (entering at u_i) and tier i+1 (leaving at u_{i+1})
            let m = tiers.len();
            let mut u_thresholds = Vec::with_capacity(m);
            for t in tiers {
                u_thresholds.push(comp.direction.to_perf(t.threshold)?);
            }

            // Record every threshold lying inside [a, b] (straddled when a < u < b, or touched when a == u || b == u).
            for (i, t) in tiers.iter().enumerate() {
                let u = u_thresholds[i];
                if r_cmp(a, u)?.is_le() && r_cmp(u, b)?.is_le() {
                    crossed.push(CrossedBreakpoint {
                        component_id: comp.component_id.clone(),
                        branch_id: branch_id.to_string(),
                        clause_id: t.clause_id.clone(),
                        threshold_value: t.threshold,
                    });
                }
            }

            let mut raw_pieces = Vec::new();

            // Check intersection of [a, b] with region r in 0..=m.
            for r in 0..=m {
                // Lower boundary of region r:
                //   r == 0 -> -inf
                //   r > 0  -> (u_{r-1}, closed if tiers[r-1].op == AtOrBetter else open)
                let lo_ok = if r == 0 {
                    true
                } else {
                    let u_lo = u_thresholds[r - 1];
                    match tiers[r - 1].op {
                        ThresholdOp::AtOrBetter => r_cmp(b, u_lo)?.is_ge(),
                        ThresholdOp::StrictlyBetter => r_cmp(b, u_lo)?.is_gt(),
                    }
                };
                // Upper boundary of region r:
                //   r == m -> +inf
                //   r < m  -> (u_r, open if tiers[r].op == AtOrBetter else closed)
                let hi_ok = if r == m {
                    true
                } else {
                    let u_hi = u_thresholds[r];
                    match tiers[r].op {
                        ThresholdOp::AtOrBetter => r_cmp(a, u_hi)?.is_lt(),
                        ThresholdOp::StrictlyBetter => r_cmp(a, u_hi)?.is_le(),
                    }
                };
                // Also ensure region's lower bound <= upper bound (always true because u_thresholds strictly increase).
                if lo_ok && hi_ok {
                    let (clause_id, raw_val) = if r == 0 {
                        (below_first_clause_id.as_str(), *below_first_payout)
                    } else {
                        (tiers[r - 1].clause_id.as_str(), tiers[r - 1].payout_factor)
                    };
                    let val = r_clamp(raw_val, *floor, *cap)?;
                    let piece = ImagePiece {
                        lower: val,
                        upper: val,
                    };
                    raw_pieces.push(piece);
                    attrs.push(ClausePieceAttribution {
                        clause_id: clause_id.to_string(),
                        piece,
                    });
                }
            }

            Ok((ImageSet::from_pieces(raw_pieces)?, crossed, attrs))
        }
        PayoutSchedule::PiecewiseLinear {
            below_first_clause_id,
            below_first_payout,
            above_last_clause_id,
            above_last_payout,
            knots,
            floor,
            cap,
        } => {
            let m = knots.len();
            let mut u_knots = Vec::with_capacity(m);
            for k in knots {
                u_knots.push(comp.direction.to_perf(k.metric_value)?);
            }

            for (i, k) in knots.iter().enumerate() {
                let u = u_knots[i];
                if r_cmp(a, u)?.is_le() && r_cmp(u, b)?.is_le() {
                    crossed.push(CrossedBreakpoint {
                        component_id: comp.component_id.clone(),
                        branch_id: branch_id.to_string(),
                        clause_id: k.clause_id.clone(),
                        threshold_value: k.metric_value,
                    });
                }
            }

            let mut raw_pieces = Vec::new();

            // 1. Flat tail strictly below u_0 (or at u_0 when a < u_0).
            if r_cmp(a, u_knots[0])?.is_lt() {
                let val = r_clamp(*below_first_payout, *floor, *cap)?;
                let piece = ImagePiece {
                    lower: val,
                    upper: val,
                };
                raw_pieces.push(piece);
                attrs.push(ClausePieceAttribution {
                    clause_id: below_first_clause_id.clone(),
                    piece,
                });
            }

            // 2. Each linear segment [u_i, u_{i+1}] intersected with [a, b].
            for i in 0..(m - 1) {
                let seg_lo = r_max(a, u_knots[i])?;
                let seg_hi = r_min(b, u_knots[i + 1])?;
                if r_cmp(seg_lo, seg_hi)?.is_le() {
                    let du = r_sub(u_knots[i + 1], u_knots[i])?;
                    let df = r_sub(knots[i + 1].payout_factor, knots[i].payout_factor)?;
                    let slope = r_div(df, du)?;
                    let f_lo = r_add(
                        knots[i].payout_factor,
                        r_mul(slope, r_sub(seg_lo, u_knots[i])?)?,
                    )?;
                    let f_hi = r_add(
                        knots[i].payout_factor,
                        r_mul(slope, r_sub(seg_hi, u_knots[i])?)?,
                    )?;
                    // On a monotone linear segment, clamping [min(f_lo, f_hi), max(f_lo, f_hi)] to [floor, cap]
                    // gives the exact image of clamp(f(u), floor, cap) over [seg_lo, seg_hi].
                    let y_lo = r_clamp(r_min(f_lo, f_hi)?, *floor, *cap)?;
                    let y_hi = r_clamp(r_max(f_lo, f_hi)?, *floor, *cap)?;
                    let piece = ImagePiece {
                        lower: y_lo,
                        upper: y_hi,
                    };
                    raw_pieces.push(piece);
                    attrs.push(ClausePieceAttribution {
                        clause_id: format!("{}..{}", knots[i].clause_id, knots[i + 1].clause_id),
                        piece,
                    });
                }
            }

            // 3. Flat tail strictly above u_{m-1}.
            if r_cmp(b, u_knots[m - 1])?.is_gt() {
                let val = r_clamp(*above_last_payout, *floor, *cap)?;
                let piece = ImagePiece {
                    lower: val,
                    upper: val,
                };
                raw_pieces.push(piece);
                attrs.push(ClausePieceAttribution {
                    clause_id: above_last_clause_id.clone(),
                    piece,
                });
            }

            Ok((ImageSet::from_pieces(raw_pieces)?, crossed, attrs))
        }
    }
}

/// Evaluate a [`SchemeSpec`] over admitted metric definitions and rounding intervals (`BD-353`).
///
/// - Refuses safety-gate metrics (`G-HELM-1`), wrong metric vintages (`FMINE-REF-502`), mismatched
///   metric definitions or units (`FMINE-REF-107`), and reversed/invalid intervals (`FMINE-REF-109`).
/// - Keeps any `AdjustmentPolicy::Unresolved` component explicitly unresolved and emits an
///   `AmbiguityWarning` naming the missing clause rather than fabricating a factor.
/// - Combines resolved components via exact Minkowski sum while keeping definition branches apart.
pub fn evaluate_scheme_exposure(
    spec: &SchemeSpec,
    input: &SchemeEvalInput,
) -> Result<SchemeEvaluation, Refusal> {
    if !is_valid_id(&spec.scheme_id)
        || !is_valid_id(&spec.role_reviewed_version)
        || spec.components.is_empty()
        || spec.components.len() > MAX_SCHEME_COMPONENTS
    {
        return Err(domain(format!(
            "scheme spec requires valid scheme_id, role_reviewed_version, and 1..={MAX_SCHEME_COMPONENTS} components"
        )));
    }

    let mut seen_comps = BTreeSet::new();
    let mut weight_sum = ZERO;
    for comp in &spec.components {
        if !is_valid_id(&comp.component_id)
            || !seen_comps.insert(comp.component_id.as_str())
            || !is_valid_id(&comp.metric.definition_id)
            || !is_valid_id(&comp.metric.expected_vintage)
            || !is_valid_id(&comp.metric.unit)
        {
            return Err(domain(format!(
                "invalid or duplicate scheme component '{}'",
                comp.component_id
            )));
        }
        if is_safety_metric_id(&comp.metric.definition_id)
            || is_safety_metric_id(&comp.component_id)
        {
            return Err(domain(format!(
                "G-HELM-1 violation: safety/critical-control gate '{}' cannot be priced in a compensation formula",
                comp.component_id
            )));
        }
        if comp.weight.signum() <= 0 || r_cmp(comp.weight, ONE)?.is_gt() {
            return Err(domain(format!(
                "component '{}' weight ({}) must lie in (0, 1]",
                comp.component_id,
                fmt_rat(comp.weight)
            )));
        }
        weight_sum = r_add(weight_sum, comp.weight)?;
        validate_schedule(&comp.component_id, comp.direction, &comp.schedule)?;
    }
    if r_cmp(weight_sum, ONE)?.is_gt() {
        return Err(domain(format!(
            "scheme component weights sum to {} > 1",
            fmt_rat(weight_sum)
        )));
    }
    for supplied_comp in input.branches_by_component.keys() {
        if !seen_comps.contains(supplied_comp.as_str()) {
            return Err(basis_refusal(format!(
                "input supplies branches for unknown scheme component '{supplied_comp}'"
            )));
        }
    }

    let mut outcomes = Vec::with_capacity(spec.components.len());
    let mut ambiguity_warnings = Vec::new();
    let mut structured_logs = Vec::new();
    let mut resolved_branch_lists: Vec<(&SchemeComponent, Vec<ComponentBranchResult>)> = Vec::new();

    for comp in &spec.components {
        match &comp.metric.adjustment_policy {
            AdjustmentPolicy::Unresolved {
                missing_clause,
                source_locator,
            } => {
                if missing_clause.trim().is_empty() || source_locator.trim().is_empty() {
                    return Err(domain(format!(
                        "unresolved adjustment policy on '{}' must name missing_clause and source_locator",
                        comp.component_id
                    )));
                }
                ambiguity_warnings.push(format!(
                    "{}: {} [source: {}]",
                    comp.component_id, missing_clause, source_locator
                ));
                structured_logs.push(SchemeEvalLogRow {
                    component_id: comp.component_id.clone(),
                    branch_id: "unresolved".to_string(),
                    input_lower: None,
                    input_upper: None,
                    breakpoints_crossed: Vec::new(),
                    image_summary: format!("Unresolved({missing_clause})"),
                });
                outcomes.push(ComponentOutcome::Unresolved {
                    component_id: comp.component_id.clone(),
                    weight: comp.weight,
                    missing_clause: missing_clause.clone(),
                    source_locator: source_locator.clone(),
                });
            }
            AdjustmentPolicy::Disclosed {
                policy_id,
                locator,
                source_sha256,
            } => {
                if !is_valid_id(policy_id)
                    || locator.trim().is_empty()
                    || source_sha256.trim().is_empty()
                {
                    return Err(domain(format!(
                        "disclosed adjustment policy on '{}' requires policy_id, locator, and source_sha256",
                        comp.component_id
                    )));
                }
                let branch_results = match &comp.schedule {
                    PayoutSchedule::Fixed {
                        clause_id,
                        payout_factor,
                    } => {
                        let unw = ImageSet::point(*payout_factor);
                        let wtd = unw.scale_positive(comp.weight)?;
                        let summary = format_image_set(&wtd);
                        structured_logs.push(SchemeEvalLogRow {
                            component_id: comp.component_id.clone(),
                            branch_id: "fixed".to_string(),
                            input_lower: Some(*payout_factor),
                            input_upper: Some(*payout_factor),
                            breakpoints_crossed: Vec::new(),
                            image_summary: summary,
                        });
                        vec![ComponentBranchResult {
                            branch_id: "fixed".to_string(),
                            input_lower: *payout_factor,
                            input_upper: *payout_factor,
                            unweighted_image: unw,
                            weighted_image: wtd,
                            crossed_breakpoints: Vec::new(),
                            clause_attributions: vec![ClausePieceAttribution {
                                clause_id: clause_id.clone(),
                                piece: ImagePiece {
                                    lower: *payout_factor,
                                    upper: *payout_factor,
                                },
                            }],
                        }]
                    }
                    _ => {
                        let branches = input
                            .branches_by_component
                            .get(&comp.component_id)
                            .ok_or_else(|| {
                                basis_refusal(format!(
                                    "missing admitted metric branches for component '{}'",
                                    comp.component_id
                                ))
                            })?;
                        if branches.is_empty() || branches.len() > MAX_METRIC_BRANCHES {
                            return Err(domain(format!(
                                "component '{}' requires 1..={MAX_METRIC_BRANCHES} admitted branches",
                                comp.component_id
                            )));
                        }
                        let mut seen_b = BTreeSet::new();
                        let mut res = Vec::with_capacity(branches.len());
                        for br in branches {
                            if !is_valid_id(&br.branch_id) || !seen_b.insert(br.branch_id.as_str())
                            {
                                return Err(domain(format!(
                                    "invalid or duplicate branch_id '{}' on component '{}'",
                                    br.branch_id, comp.component_id
                                )));
                            }
                            if br.vintage != comp.metric.expected_vintage {
                                return Err(stale_vintage(format!(
                                    "component '{}' branch '{}' vintage '{}' disagrees with expected vintage '{}'",
                                    comp.component_id,
                                    br.branch_id,
                                    br.vintage,
                                    comp.metric.expected_vintage
                                )));
                            }
                            if br.definition_id != comp.metric.definition_id {
                                return Err(basis_refusal(format!(
                                    "component '{}' branch '{}' definition '{}' disagrees with spec '{}'",
                                    comp.component_id,
                                    br.branch_id,
                                    br.definition_id,
                                    comp.metric.definition_id
                                )));
                            }
                            if br.unit != comp.metric.unit {
                                return Err(basis_refusal(format!(
                                    "component '{}' branch '{}' unit '{}' disagrees with spec '{}'",
                                    comp.component_id, br.branch_id, br.unit, comp.metric.unit
                                )));
                            }
                            if r_cmp(br.lower, br.upper)?.is_gt() {
                                return Err(domain(format!(
                                    "component '{}' branch '{}' interval has lower > upper",
                                    comp.component_id, br.branch_id
                                )));
                            }
                            let (unw, crossed, attrs) = evaluate_schedule_interval(
                                comp,
                                &br.branch_id,
                                br.lower,
                                br.upper,
                            )?;
                            let wtd = unw.scale_positive(comp.weight)?;
                            let bp_names: Vec<String> =
                                crossed.iter().map(|c| c.clause_id.clone()).collect();
                            structured_logs.push(SchemeEvalLogRow {
                                component_id: comp.component_id.clone(),
                                branch_id: br.branch_id.clone(),
                                input_lower: Some(br.lower),
                                input_upper: Some(br.upper),
                                breakpoints_crossed: bp_names,
                                image_summary: format_image_set(&wtd),
                            });
                            res.push(ComponentBranchResult {
                                branch_id: br.branch_id.clone(),
                                input_lower: br.lower,
                                input_upper: br.upper,
                                unweighted_image: unw,
                                weighted_image: wtd,
                                crossed_breakpoints: crossed,
                                clause_attributions: attrs,
                            });
                        }
                        res
                    }
                };
                outcomes.push(ComponentOutcome::Resolved {
                    component_id: comp.component_id.clone(),
                    weight: comp.weight,
                    branches: branch_results.clone(),
                });
                resolved_branch_lists.push((comp, branch_results));
            }
        }
    }

    let disposition = if ambiguity_warnings.is_empty() {
        SchemeDisposition::Resolved
    } else {
        SchemeDisposition::AmbiguityWarning
    };

    let (combined_branches, overall_union_image) = if disposition == SchemeDisposition::Resolved {
        // Exact Minkowski sum over the cartesian product of per-component definition branches,
        // keeping distinct definition branches apart (BD-353).
        let mut combos: Vec<CombinedBranchImage> = vec![CombinedBranchImage {
            branch_selection: BTreeMap::new(),
            scheme_image: ImageSet::point(ZERO),
            crossed_breakpoints: Vec::new(),
        }];
        for (comp, branches) in &resolved_branch_lists {
            if combos.len().saturating_mul(branches.len()) > MAX_COMBINED_BRANCHES {
                return Err(domain(format!(
                    "cartesian definition branch combinations exceed maximum {MAX_COMBINED_BRANCHES}"
                )));
            }
            let mut next = Vec::with_capacity(combos.len() * branches.len());
            for cur in &combos {
                for br in branches {
                    let mut sel = cur.branch_selection.clone();
                    sel.insert(comp.component_id.clone(), br.branch_id.clone());
                    let img = cur.scheme_image.minkowski_add(&br.weighted_image)?;
                    let mut bps = cur.crossed_breakpoints.clone();
                    bps.extend(br.crossed_breakpoints.iter().cloned());
                    next.push(CombinedBranchImage {
                        branch_selection: sel,
                        scheme_image: img,
                        crossed_breakpoints: bps,
                    });
                }
            }
            combos = next;
        }
        let mut union_img: Option<ImageSet> = None;
        for c in &combos {
            union_img = match union_img {
                None => Some(c.scheme_image.clone()),
                Some(acc) => Some(acc.union_with(&c.scheme_image)?),
            };
        }
        (combos, union_img)
    } else {
        (Vec::new(), None)
    };

    let mut enc = Encoder::new_frame(*b"SCHM", 1);
    enc.put_str(&spec.scheme_id);
    enc.put_str(&spec.role_reviewed_version);
    enc.put_u8(u8::from(disposition == SchemeDisposition::Resolved));
    enc.put_u64(combined_branches.len() as u64);
    for cb in &combined_branches {
        for (k, v) in &cb.branch_selection {
            enc.put_str(k);
            enc.put_str(v);
        }
        enc.put_u64(cb.scheme_image.pieces().len() as u64);
        for p in cb.scheme_image.pieces() {
            enc_rat(&mut enc, p.lower);
            enc_rat(&mut enc, p.upper);
        }
    }
    enc.put_u64(ambiguity_warnings.len() as u64);
    for w in &ambiguity_warnings {
        enc.put_str(w);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SchemeEvaluation {
        scheme_id: spec.scheme_id.clone(),
        role_reviewed_version: spec.role_reviewed_version.clone(),
        disposition,
        components: outcomes,
        combined_branches,
        overall_union_image,
        ambiguity_warnings,
        structured_logs,
        no_claim: SCHEME_NO_CLAIM,
        digest_hex,
    })
}

/// Public-lane 2026 Circular scorecard capture fixture (`FACT E605–E608`, `OPEN-BULL-1`, `BD-353`).
///
/// Records the publicly printed gold AISC row (`18.75%` weight; threshold/target/stretch
/// `$1,565 / $1,423 / $1,352` per oz vs. FY2025 reported `$1,637/oz`) with `AdjustmentPolicy::Unresolved`
/// because the Circular discloses no reconciliation bridge from `$1,637` to `$1,423` (`E608`).
/// Contains zero personal data, names no individual, and implies no issuer affiliation.
pub fn public_circular_2026_aisc_ambiguity_spec() -> Result<SchemeSpec, Refusal> {
    let w_aisc = Rat::new(1_875, 10_000).map_err(|_| numerical("weight"))?;
    Ok(SchemeSpec {
        scheme_id: "public.circular_2026.scorecard_aisc_capture@v1".to_string(),
        role_reviewed_version: "2026-circular-public-capture-v1".to_string(),
        components: vec![SchemeComponent {
            component_id: "gold_aisc".to_string(),
            weight: w_aisc,
            metric: MetricRef {
                definition_id: "gold.aisc.usd_per_oz.sold_attributable".to_string(),
                expected_vintage: "FY2025-circular-2026".to_string(),
                unit: "USD/oz".to_string(),
                adjustment_policy: AdjustmentPolicy::Unresolved {
                    missing_clause: "adjustment from reported $1,637/oz to scored $1,423/oz not disclosed (E608; OPEN-BULL-1)".to_string(),
                    source_locator: "planning/research/W5_figure_verification.md:322-329 (E605-E608)".to_string(),
                },
            },
            direction: MetricDirection::LowerBetter,
            schedule: PayoutSchedule::PiecewiseLinear {
                below_first_clause_id: "aisc_worse_than_1565".to_string(),
                below_first_payout: ZERO,
                above_last_clause_id: "aisc_better_than_1352".to_string(),
                above_last_payout: Rat::from_integer(2),
                knots: vec![
                    LinearKnot {
                        clause_id: "e605_threshold_1565".to_string(),
                        metric_value: Rat::from_integer(1_565),
                        payout_factor: ZERO,
                    },
                    LinearKnot {
                        clause_id: "e605_target_1423".to_string(),
                        metric_value: Rat::from_integer(1_423),
                        payout_factor: ONE,
                    },
                    LinearKnot {
                        clause_id: "e605_stretch_1352".to_string(),
                        metric_value: Rat::from_integer(1_352),
                        payout_factor: Rat::from_integer(2),
                    },
                ],
                floor: ZERO,
                cap: Rat::from_integer(2),
            },
        }],
    })
}
