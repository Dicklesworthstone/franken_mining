//! Determinism: BitwisePortable (exact conservative integer scaling of `fmine-plan::blend`
//! stoichiometric constraints into signed `ScheduleProblem` rows, deterministic TopoSort + local
//! search, Lagrangian dual upper bound, independent `fmine-plan::blend` verification, and
//! `FMT-PCERT-1` `PlanCertificate` sealing; zero std transcendentals or threads).
//!
//! Bridges `fmine-plan::blend` (`K3`, `BD-306`/`BD-319`, plan §15.6) directly into
//! `fmine-optimize::toposort` (`E`, `BD-250`/`BD-253`, plan §15.4):
//! - Compiles two-sided stoichiometric feed windows `L * Σ t_b <= Σ a_b * t_b <= U * Σ t_b` into
//!   exact signed `ScheduleProblem` upper-limit rows (`limit = 0`, rounded toward `+∞` so integer
//!   feasibility strictly implies continuous stoichiometric feasibility).
//! - Runs deterministic value-first and blend-donor-first TopoSort starts followed by
//!   `toposort::search::improve`.
//! - Independently verifies every non-empty scheduled period through
//!   `fmine_plan::blend::evaluate_two_sided_blend_window` (`BlendWindowForm::HardScheduleCap`).
//! - Computes a replayed global Lagrangian dual bound (`toposort::lp::lagrangian_bound`) and seals
//!   a self-verifying `FMT-PCERT-1` `PlanCertificate` recording `BlendWindowForm::ScheduleCap`.

use std::cmp::Reverse;

use fmine_core::plan_cert::PlanCertificate;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_plan::blend::{
    BlendWindowForm as PlanBlendWindowForm, DeleteriousAttributes, ElementWindowSpec,
    RefractoryFeedParcel, TwoSidedBlendInput, TwoSidedBlendReport, evaluate_two_sided_blend_window,
};
use fmine_units::{Dry, Mass, Qty};

use crate::cutoff::refractory::BlendWindowForm as CertBlendWindowForm;
use crate::pitflow::ClosureProblem;
use crate::plan_cert::{PlanCertMetadata, certify_whole_block_schedule};

use super::{MAX_PERIODS, ScheduleCheck, ScheduleProblem, check, greedy, lp, search};

/// Maximum local-search improvement rounds admitted by [`solve_and_certify_blend_schedule`].
pub const MAX_BLEND_SEARCH_ROUNDS: usize = 1_000;

/// Maximum Lagrangian dual subgradient steps admitted by [`solve_and_certify_blend_schedule`].
pub const MAX_BLEND_LAGRANGIAN_STEPS: usize = 4_096;

fn domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail.into())
}

fn cert_failed(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail.into())
}

/// One mineable block carrying scaled integer economic value, dry tonnage, and deleterious
/// stoichiometric chemistry from `fmine-plan::blend`.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendBlock {
    pub block_id: String,
    pub value: i64,
    pub tonnes: Qty<Mass, Dry>,
    pub attrs: DeleteriousAttributes,
}

/// Multi-period precedence-constrained scheduling request enforcing two-sided `fmine-plan::blend`
/// stoichiometric windows as hard period schedule caps.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendScheduleRequest {
    pub circuit_id: String,
    pub periods: usize,
    pub blocks: Vec<BlendBlock>,
    /// Precedence pairs `(block, required_block)`: mining `block` requires `required_block` to be
    /// mined in the same period or earlier.
    pub requires: Vec<(u32, u32)>,
    /// Per-period upper dry tonnage capacity (length must equal `periods`).
    pub period_tonnage_caps: Vec<Qty<Mass, Dry>>,
    /// Two-sided stoichiometric feed windows enforced in every non-empty period.
    pub windows: Vec<ElementWindowSpec>,
    /// Integer discount rate numerator (`discount = discount_rate_scaled / discount_rate_scale`).
    pub discount_rate_scaled: i64,
    /// Positive integer discount rate denominator (e.g. `10_000` for basis points).
    pub discount_rate_scale: i64,
    /// Positive integer scale applied to dry tonnage (`ceil` for block use, `floor` for cap).
    pub tonnage_scale: i64,
    /// Positive integer scale applied to signed blend deviations (`ceil` toward `+∞` so integer
    /// feasibility never loosens continuous stoichiometry).
    pub blend_scale: i64,
    /// Local-search round budget (`0..=MAX_BLEND_SEARCH_ROUNDS`).
    pub search_rounds: usize,
    /// Global Lagrangian dual step budget (`1..=MAX_BLEND_LAGRANGIAN_STEPS`).
    pub lagrangian_steps: usize,
}

/// Independent `fmine-plan::blend` stoichiometric audit for one non-empty scheduled period.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodBlendVerification {
    pub period: u32,
    pub block_indices: Vec<u32>,
    pub report: TwoSidedBlendReport,
}

/// Certified multi-period blend schedule bridging `fmine-plan::blend`, `fmine-optimize::toposort`,
/// global Lagrangian duality, and `FMT-PCERT-1` `PlanCertificate` sealing.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendScheduleOutcome {
    pub problem: ScheduleProblem,
    pub schedule: Vec<Option<u32>>,
    pub check: ScheduleCheck,
    pub discounted_value: i128,
    pub lagrangian: lp::Lagrangian,
    pub period_blends: Vec<PeriodBlendVerification>,
    pub certificate: PlanCertificate,
}

fn attr_value(attrs: &DeleteriousAttributes, element: &str) -> Result<f64, Refusal> {
    let val = match element {
        "SS" => attrs.sulfide_sulfur_pct.value(),
        "CO3" => attrs.co3_pct.value(),
        "TCM" => attrs.tcm_pct.value(),
        "As" => attrs.arsenic_ppm.value(),
        "Hg" => attrs.mercury_ppm.value(),
        "PRI" => attrs.preg_rob_index.value(),
        other => {
            return Err(domain(format!(
                "plan_blend: unsupported stoichiometric element '{other}'"
            )));
        }
    };
    if !val.is_finite() || val < 0.0 {
        return Err(domain(format!(
            "plan_blend: attribute {element} ({val}) must be finite and non-negative"
        )));
    }
    Ok(val)
}

fn checked_ceil_i64(x: f64, label: &str) -> Result<i64, Refusal> {
    if !x.is_finite() {
        return Err(cert_failed(format!("plan_blend: non-finite {label}")));
    }
    let c = x.ceil();
    // Stay well inside exact i64 representable range (2^53 avoids float-to-int UB/saturation).
    if !(-9_007_199_254_740_992.0..=9_007_199_254_740_992.0).contains(&c) {
        return Err(cert_failed(format!(
            "plan_blend: scaled integer {label} ({c}) exceeds exact i64 precision guard"
        )));
    }
    Ok(c as i64)
}

fn checked_floor_nonneg_i64(x: f64, label: &str) -> Result<i64, Refusal> {
    if !x.is_finite() || x < 0.0 {
        return Err(domain(format!(
            "plan_blend: {label} ({x}) must be finite and non-negative"
        )));
    }
    let f = x.floor();
    if f > 9_007_199_254_740_992.0 {
        return Err(cert_failed(format!(
            "plan_blend: scaled capacity {label} ({f}) exceeds exact i64 precision guard"
        )));
    }
    Ok(f as i64)
}

/// Compile a `fmine-plan::blend` multi-period refractory block schedule into signed
/// [`ScheduleProblem`] rows, solve via multi-start TopoSort + local search, independently audit
/// every non-empty period through [`evaluate_two_sided_blend_window`], compute a global Lagrangian
/// dual upper bound, and seal a self-verifying `FMT-PCERT-1` [`PlanCertificate`].
///
/// # Errors
/// Refuses invalid dimensions, unsupported or non-finite chemistry, integer scaling overflow,
/// infeasible stoichiometric blends, or failed dual/certificate replays (`FMINE-REF-109` /
/// `FMINE-REF-207`).
pub fn solve_and_certify_blend_schedule(
    request: &BlendScheduleRequest,
    meta: &PlanCertMetadata,
) -> Result<BlendScheduleOutcome, Refusal> {
    if request.circuit_id.trim().is_empty() {
        return Err(domain("plan_blend: circuit_id must be non-empty"));
    }
    if request.periods == 0 || request.periods > MAX_PERIODS {
        return Err(domain(format!(
            "plan_blend: periods {} outside 1..={MAX_PERIODS}",
            request.periods
        )));
    }
    if request.blocks.is_empty() {
        return Err(domain("plan_blend: blocks must be non-empty"));
    }
    if request.period_tonnage_caps.len() != request.periods {
        return Err(domain(format!(
            "plan_blend: {} period_tonnage_caps for {} periods",
            request.period_tonnage_caps.len(),
            request.periods
        )));
    }
    if request.windows.is_empty() {
        return Err(domain("plan_blend: windows must be non-empty"));
    }
    if request.tonnage_scale <= 0 || request.blend_scale <= 0 {
        return Err(domain(
            "plan_blend: tonnage_scale and blend_scale must be strictly positive",
        ));
    }
    if request.search_rounds > MAX_BLEND_SEARCH_ROUNDS {
        return Err(domain(format!(
            "plan_blend: search_rounds {} exceeds {MAX_BLEND_SEARCH_ROUNDS}",
            request.search_rounds
        )));
    }
    if request.lagrangian_steps == 0 || request.lagrangian_steps > MAX_BLEND_LAGRANGIAN_STEPS {
        return Err(domain(format!(
            "plan_blend: lagrangian_steps {} outside 1..={MAX_BLEND_LAGRANGIAN_STEPS}",
            request.lagrangian_steps
        )));
    }

    let n = request.blocks.len();
    let mut weights = Vec::with_capacity(n);
    let mut tonnage_uses = Vec::with_capacity(n);
    let t_scale = request.tonnage_scale as f64;
    let b_scale = request.blend_scale as f64;

    for (idx, b) in request.blocks.iter().enumerate() {
        if b.block_id.trim().is_empty() {
            return Err(domain(format!(
                "plan_blend: block {idx} block_id must be non-empty"
            )));
        }
        let t = b.tonnes.value();
        if !t.is_finite() || t <= 0.0 {
            return Err(domain(format!(
                "plan_blend: block '{}' tonnes ({t}) must be finite and > 0",
                b.block_id
            )));
        }
        // Validate every attribute field eagerly before compiling blend rows.
        for el in ["SS", "CO3", "TCM", "As", "Hg", "PRI"] {
            let _ = attr_value(&b.attrs, el)?;
        }
        weights.push(b.value);
        tonnage_uses.push(checked_ceil_i64(t * t_scale, "block tonnage")?);
    }

    let mut tonnage_caps = Vec::with_capacity(request.periods);
    for (p, cap) in request.period_tonnage_caps.iter().enumerate() {
        tonnage_caps.push(checked_floor_nonneg_i64(
            cap.value() * t_scale,
            &format!("period {p} tonnage cap"),
        )?);
    }

    let mut usage = vec![tonnage_uses];
    let mut limits = vec![tonnage_caps];
    let zero_caps = vec![0_i64; request.periods];

    for w in &request.windows {
        let lo = w.min_inclusive.map(Qty::value);
        let hi = w.max_inclusive.map(Qty::value);
        if lo.is_none() && hi.is_none() {
            return Err(domain(format!(
                "plan_blend: window '{}' must declare at least one bound",
                w.element
            )));
        }
        if let Some(l) = lo
            && (!l.is_finite() || l < 0.0)
        {
            return Err(domain(format!(
                "plan_blend: window '{}' min_inclusive ({l}) must be finite and >= 0",
                w.element
            )));
        }
        if let Some(u) = hi
            && (!u.is_finite() || u < 0.0)
        {
            return Err(domain(format!(
                "plan_blend: window '{}' max_inclusive ({u}) must be finite and >= 0",
                w.element
            )));
        }
        if let (Some(l), Some(u)) = (lo, hi)
            && l > u
        {
            return Err(domain(format!(
                "plan_blend: window '{}' has min ({l}) > max ({u})",
                w.element
            )));
        }

        if let Some(u) = hi {
            let mut row = Vec::with_capacity(n);
            for b in &request.blocks {
                let a = attr_value(&b.attrs, &w.element)?;
                let delta = (a - u) * b.tonnes.value() * b_scale;
                row.push(checked_ceil_i64(
                    delta,
                    &format!("{} upper blend", w.element),
                )?);
            }
            usage.push(row);
            limits.push(zero_caps.clone());
        }
        if let Some(l) = lo {
            let mut row = Vec::with_capacity(n);
            for b in &request.blocks {
                let a = attr_value(&b.attrs, &w.element)?;
                let delta = (l - a) * b.tonnes.value() * b_scale;
                row.push(checked_ceil_i64(
                    delta,
                    &format!("{} lower blend", w.element),
                )?);
            }
            usage.push(row);
            limits.push(zero_caps.clone());
        }
    }

    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    for &(from, req) in &request.requires {
        let from_idx = from as usize;
        let req_idx = req as usize;
        if from_idx >= n || req_idx >= n {
            return Err(domain(format!(
                "plan_blend: precedence edge ({from}, {req}) out of bounds for {n} blocks"
            )));
        }
        adj[from_idx].push(req);
    }
    let mut offsets = Vec::with_capacity(n + 1);
    let mut targets = Vec::with_capacity(request.requires.len());
    offsets.push(0);
    for mut nbrs in adj {
        nbrs.sort_unstable();
        nbrs.dedup();
        targets.extend(nbrs);
        offsets.push(targets.len());
    }

    let closure = ClosureProblem::new(weights, offsets, targets)?;
    let problem = ScheduleProblem::new(closure, request.periods, usage, limits)?;
    let factors = search::discount_factors(
        request.discount_rate_scaled,
        request.discount_rate_scale,
        request.periods,
    )?;

    // Start 1: value-descending rank.
    let mut order_value: Vec<usize> = (0..n).collect();
    order_value.sort_by_key(|&b| (Reverse(request.blocks[b].value), b));
    let mut rank_value = vec![None; n];
    for (pos, b) in order_value.into_iter().enumerate() {
        rank_value[b] = Some(pos as i64);
    }

    // Start 2: blend-donor-first rank (blocks with <= 0 usage across all blend rows enter first to
    // open stoichiometric headroom for high-value borrower blocks).
    let mut order_donor: Vec<usize> = (0..n).collect();
    order_donor.sort_by_key(|&b| {
        let max_blend_use = (1..problem.resources())
            .filter_map(|r| problem.usage(r).map(|u| u[b]))
            .max()
            .unwrap_or(0);
        let is_borrower = max_blend_use > 0;
        (
            is_borrower,
            max_blend_use,
            Reverse(request.blocks[b].value),
            b,
        )
    });
    let mut rank_donor = vec![None; n];
    for (pos, b) in order_donor.into_iter().enumerate() {
        rank_donor[b] = Some(pos as i64);
    }

    let mut best_schedule = vec![None; n];
    let mut best_value = 0_i128;

    for rank in [&rank_value, &rank_donor] {
        let seed = greedy(&problem, rank)?;
        let improved = search::improve(&problem, &seed, &factors, request.search_rounds)?;
        let val = search::discounted_value(&problem, &improved.schedule, &factors)?;
        if val > best_value {
            best_value = val;
            best_schedule = improved.schedule;
        }
    }

    let checked = check(&problem, &best_schedule)?;
    if !checked.feasible() {
        return Err(cert_failed(
            "plan_blend: selected schedule failed toposort::check feasibility",
        ));
    }

    // Independently verify every non-empty period with fmine-plan::blend::evaluate_two_sided_blend_window.
    let mut period_blends = Vec::new();
    for p in 0..request.periods {
        let p_u32 = u32::try_from(p)
            .map_err(|_| cert_failed(format!("plan_blend: period {p} does not fit u32")))?;
        let mut block_indices = Vec::new();
        let mut parcels = Vec::new();
        for (b_idx, slot) in best_schedule.iter().enumerate() {
            if *slot == Some(p_u32) {
                let b = &request.blocks[b_idx];
                block_indices.push(
                    u32::try_from(b_idx)
                        .map_err(|_| cert_failed("plan_blend: block index overflow"))?,
                );
                parcels.push(RefractoryFeedParcel {
                    parcel_id: b.block_id.clone(),
                    tonnes: b.tonnes,
                    attrs: b.attrs,
                });
            }
        }
        if parcels.is_empty() {
            continue;
        }
        let report = evaluate_two_sided_blend_window(&TwoSidedBlendInput {
            circuit_id: request.circuit_id.clone(),
            blend_form: PlanBlendWindowForm::HardScheduleCap,
            parcels,
            windows: request.windows.clone(),
        })?;
        if !report.all_windows_satisfied {
            return Err(cert_failed(format!(
                "plan_blend: period {p} breached stoichiometric window on circuit '{}'",
                request.circuit_id
            )));
        }
        period_blends.push(PeriodBlendVerification {
            period: p_u32,
            block_indices,
            report,
        });
    }

    let lagrangian =
        lp::lagrangian_bound(&problem, &factors, best_value, request.lagrangian_steps)?;
    let sealed_meta = meta
        .clone()
        .with_blend_window_form(CertBlendWindowForm::ScheduleCap, &request.circuit_id);
    let certificate = certify_whole_block_schedule(
        &sealed_meta,
        &problem,
        [request.discount_rate_scaled, request.discount_rate_scale],
        &factors,
        &best_schedule,
        best_value,
        &lagrangian,
    )?;

    Ok(BlendScheduleOutcome {
        problem,
        schedule: best_schedule,
        check: checked,
        discounted_value: best_value,
        lagrangian,
        period_blends,
        certificate,
    })
}
