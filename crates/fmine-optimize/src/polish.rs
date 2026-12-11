//! TopoSort-guided primal feasibility polishing and `PlanCertificate` (`FMT-PCERT-1`) sealing from
//! Bienstock–Zuckerberg LP solutions (`NB-22.2`, plan §15.4 & §15.6).
//!
//! Determinism: DeterministicPerIsa for PCPSP (via `toposort::pcpsp::planning`), BitwisePortable
//! for CPIT (exact `i64`/`i128` TopoSort, local search, feasibility checking, and full-model
//! Lagrangian replay). Every accepted primal schedule and dual upper bound is independently
//! re-verified in exact integer arithmetic before sealing into `FMT-PCERT-1`.

use std::collections::BTreeMap;

use fmine_core::plan_cert::PlanCertificate;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_plan::blend::{
    BlendWindowForm, DeleteriousAttributes, ElementWindowSpec, RefractoryFeedParcel,
    TwoSidedBlendInput, TwoSidedBlendReport, evaluate_two_sided_blend_window,
};
use fmine_units::{Dry, Mass, Qty};

use crate::bz::{BzCpitSolution, BzPcpspSolution};
use crate::plan_cert::{PlanCertMetadata, certify_pcpsp_plan, certify_whole_block_schedule};
use crate::toposort::lp::{self as cpit_lp, Lagrangian};
use crate::toposort::pcpsp::{self, PcpspModel};
use crate::toposort::search::{discount_factors, discounted_value};
use crate::toposort::{ScheduleCheck, ScheduleProblem, check};

fn refuse_cert(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

fn refuse_domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

/// Per-block dry tonnage and deleterious chemistry for optional stoichiometric blend auditing (`BD-319`).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockBlendParcel {
    pub parcel_id: String,
    pub tonnes: Qty<Mass, Dry>,
    pub attrs: DeleteriousAttributes,
}

/// Optional period-level two-sided stoichiometric blend specification (`fmine-plan::blend`, `E172`/`E180`).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockBlendSpec {
    pub circuit_id: String,
    pub blend_form: BlendWindowForm,
    /// Optional destination index filter for multi-destination PCPSP schedules (`None` checks all routed blocks).
    pub destination_filter: Option<u32>,
    /// One optional chemistry parcel per model block (`len() == model.blocks()`).
    pub blocks: Vec<Option<BlockBlendParcel>>,
    /// Stoichiometric lower/upper element windows enforced in every period with positive tonnage.
    pub windows: Vec<ElementWindowSpec>,
}

/// Per-period two-sided stoichiometric blend verification report across a polished schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendWindowAudit {
    pub period_reports: Vec<(u32, TwoSidedBlendReport)>,
    pub all_periods_satisfied: bool,
}

/// Independently verified whole-block CPIT schedule polished from a [`BzCpitSolution`].
#[derive(Debug, Clone, PartialEq)]
pub struct PolishedCpitPlan {
    pub schedule: Vec<Option<u32>>,
    pub checked: ScheduleCheck,
    pub factors: Vec<i64>,
    /// Exact discounted objective in `i128` at `factors`.
    pub primal_scaled: i128,
    /// Independently replayed exact `i128` full-model Lagrangian upper bound.
    pub bound: Lagrangian,
    /// Non-negative exact integer optimization gap `bound.bound - primal_scaled`.
    pub gap_scaled: i128,
    /// Optional per-period two-sided stoichiometric blend window audit (`fmine-plan::blend`).
    pub blend_audit: Option<BlendWindowAudit>,
}

impl PolishedCpitPlan {
    /// INV-002: optimization outputs never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Independently verified PCPSP split/whole schedule polished from a [`BzPcpspSolution`].
#[derive(Debug, Clone, PartialEq)]
pub struct PolishedPcpspPlan {
    /// Verified PCPSP plan carrying the tighter full-model Lagrangian upper bound.
    pub plan: pcpsp::planning::Plan,
    /// True when the BZ dual prices strictly tightened the full-model Lagrangian upper bound.
    pub bz_bound_used: bool,
    /// Optional per-period two-sided stoichiometric blend window audit (`fmine-plan::blend`).
    pub blend_audit: Option<BlendWindowAudit>,
}

impl PolishedPcpspPlan {
    /// INV-002: optimization outputs never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

fn evaluate_period_blends(
    n_blocks: usize,
    spec: &BlockBlendSpec,
    by_period: &BTreeMap<u32, Vec<RefractoryFeedParcel>>,
) -> Result<BlendWindowAudit, Refusal> {
    if spec.blocks.len() != n_blocks {
        return Err(refuse_domain(format!(
            "polish blend: expected {n_blocks} block parcels, got {}",
            spec.blocks.len()
        )));
    }
    let mut period_reports = Vec::new();
    let mut all_ok = true;
    for (&period, parcels) in by_period {
        let active: Vec<RefractoryFeedParcel> = parcels
            .iter()
            .filter(|p| p.tonnes.value() > 0.0)
            .cloned()
            .collect();
        if active.is_empty() {
            continue;
        }
        let report = evaluate_two_sided_blend_window(&TwoSidedBlendInput {
            circuit_id: format!("{}-P{period}", spec.circuit_id),
            blend_form: spec.blend_form,
            parcels: active,
            windows: spec.windows.clone(),
        })?;
        if !report.all_windows_satisfied {
            all_ok = false;
        }
        period_reports.push((period, report));
    }
    if !all_ok {
        return Err(refuse_domain(format!(
            "polish blend: schedule violates two-sided stoichiometric blend window on circuit '{}'",
            spec.circuit_id
        )));
    }
    Ok(BlendWindowAudit {
        period_reports,
        all_periods_satisfied: true,
    })
}

/// Polish a fractional [`BzCpitSolution`] into an exact precedence- and capacity-feasible CPIT
/// schedule using TopoSort starts + local search, independently verifying feasibility, discounted
/// objective, full-model Lagrangian upper bound, and optional stoichiometric blend windows.
///
/// # Errors
/// - `FMINE-REF-207` on invalid discount rate, infeasible schedule, or Lagrangian replay failure.
/// - `FMINE-REF-109` if an optional [`BlockBlendSpec`] fails stoichiometric blend verification.
pub fn polish_cpit_from_bz(
    problem: &ScheduleProblem,
    discount: [i64; 2],
    bz: &BzCpitSolution,
    max_rounds: usize,
    blend_spec: Option<&BlockBlendSpec>,
) -> Result<PolishedCpitPlan, Refusal> {
    let n_blocks = problem.blocks().node_count();
    let factors = discount_factors(discount[0], discount[1], problem.periods())?;
    let starts = cpit_lp::starts(problem, &bz.shares)?;
    let best = cpit_lp::incumbent(problem, &starts, &factors, max_rounds)?;
    let best_imp = best.searched.get(best.best);

    let (schedule, primal_scaled) = match best_imp {
        Some(imp) if imp.after > 0 => (imp.schedule.clone(), imp.after),
        _ => (vec![None; n_blocks], 0_i128),
    };

    let checked = check(problem, &schedule)?;
    if !checked.feasible() {
        return Err(refuse_cert(
            "polish cpit: polished schedule failed independent feasibility check",
        ));
    }
    let recomputed = discounted_value(problem, &schedule, &factors)?;
    if recomputed != primal_scaled {
        return Err(refuse_cert(format!(
            "polish cpit: recomputed discounted value ({recomputed}) != polished value ({primal_scaled})"
        )));
    }

    // Independently replay the BZ dual prices over the full model in exact `i128` arithmetic.
    let replay = cpit_lp::lagrangian_value(problem, &factors, &bz.exact_lagrangian.prices)?;
    if replay.bound != bz.exact_lagrangian.bound {
        return Err(refuse_cert(format!(
            "polish cpit: replayed BZ Lagrangian bound ({}) != reported ({})",
            replay.bound, bz.exact_lagrangian.bound
        )));
    }
    let gap_scaled = replay
        .bound
        .checked_sub(recomputed)
        .ok_or_else(|| refuse_cert("polish cpit: optimization gap subtraction overflows i128"))?;
    if gap_scaled < 0 {
        return Err(refuse_cert(format!(
            "polish cpit: feasible schedule ({recomputed}) exceeds replayed upper bound ({})",
            replay.bound
        )));
    }

    let blend_audit = if let Some(spec) = blend_spec {
        let mut by_period: BTreeMap<u32, Vec<RefractoryFeedParcel>> = BTreeMap::new();
        for (b, &maybe_period) in schedule.iter().enumerate() {
            let Some(period) = maybe_period else {
                continue;
            };
            if let Some(Some(parcel)) = spec.blocks.get(b) {
                by_period
                    .entry(period)
                    .or_default()
                    .push(RefractoryFeedParcel {
                        parcel_id: parcel.parcel_id.clone(),
                        tonnes: parcel.tonnes,
                        attrs: parcel.attrs,
                    });
            }
        }
        Some(evaluate_period_blends(n_blocks, spec, &by_period)?)
    } else {
        None
    };

    Ok(PolishedCpitPlan {
        schedule,
        checked,
        factors,
        primal_scaled: recomputed,
        bound: bz.exact_lagrangian.clone(),
        gap_scaled,
        blend_audit,
    })
}

/// Seal a [`PolishedCpitPlan`] into an offline-verifiable `FMT-PCERT-1` [`PlanCertificate`].
///
/// # Errors
/// - `FMINE-REF-109` if `polished.blend_audit` failed or certificate metadata is invalid.
/// - `FMINE-REF-207` if independent re-verification of schedule or bound fails.
pub fn certify_bz_cpit_plan(
    meta: &PlanCertMetadata,
    problem: &ScheduleProblem,
    discount: [i64; 2],
    polished: &PolishedCpitPlan,
) -> Result<PlanCertificate, Refusal> {
    if polished
        .blend_audit
        .as_ref()
        .is_some_and(|a| !a.all_periods_satisfied)
    {
        return Err(refuse_domain(
            "certify_bz_cpit_plan: blend window audit did not pass",
        ));
    }
    certify_whole_block_schedule(
        meta,
        problem,
        discount,
        &polished.factors,
        &polished.schedule,
        polished.primal_scaled,
        &polished.bound,
    )
}

/// Polish a fractional [`BzPcpspSolution`] into an exact precedence- and capacity-feasible PCPSP
/// schedule via TopoSort + fractional polishing (`pcpsp::planning::solve_with_guidance`), keeping
/// the tighter independently replayed full-model Lagrangian upper bound and checking optional
/// stoichiometric blend windows (`fmine-plan::blend`).
///
/// # Errors
/// - `FMINE-REF-207` on invalid options, infeasible schedule, or Lagrangian replay failure.
/// - `FMINE-REF-109` if an optional [`BlockBlendSpec`] fails stoichiometric blend verification.
pub fn polish_pcpsp_from_bz(
    model: &PcpspModel,
    options: pcpsp::planning::Options,
    outside: Option<&pcpsp::candidate::SplitSchedule>,
    bz: &BzPcpspSolution,
    blend_spec: Option<&BlockBlendSpec>,
) -> Result<PolishedPcpspPlan, Refusal> {
    let mut plan = pcpsp::planning::solve_with_guidance(model, options, outside, &bz.lp_solution)?;
    let all_blocks: Vec<usize> = (0..model.blocks()).collect();
    let bz_replay = pcpsp::lp::lagrangian_value(
        model,
        &all_blocks,
        &plan.factors,
        &bz.exact_lagrangian.prices,
    )?;
    if bz_replay.bound != bz.exact_lagrangian.bound {
        return Err(refuse_cert(format!(
            "polish pcpsp: replayed BZ Lagrangian bound ({}) != reported ({})",
            bz_replay.bound, bz.exact_lagrangian.bound
        )));
    }

    let share_scale = i128::from(plan.schedule.scale());
    let bz_bound_scaled = bz_replay
        .bound
        .checked_mul(share_scale)
        .ok_or_else(|| refuse_cert("polish pcpsp: BZ scaled bound overflows i128"))?;
    if bz_bound_scaled < plan.discounted_numerator {
        return Err(refuse_cert(format!(
            "polish pcpsp: feasible incumbent ({}) exceeds replayed BZ bound ({bz_bound_scaled})",
            plan.discounted_numerator
        )));
    }

    let bz_bound_used = if bz_replay.bound < plan.bound.bound {
        let gap = bz_bound_scaled
            .checked_sub(plan.discounted_numerator)
            .ok_or_else(|| refuse_cert("polish pcpsp: BZ gap subtraction overflows i128"))?;
        plan.bound = bz.exact_lagrangian.clone();
        plan.gap_numerator = gap;
        true
    } else {
        false
    };

    let blend_audit = if let Some(spec) = blend_spec {
        let mut by_period: BTreeMap<u32, Vec<RefractoryFeedParcel>> = BTreeMap::new();
        let scale_f = plan.schedule.scale() as f64;
        for a in plan.schedule.assignments() {
            if let Some(dest) = spec.destination_filter
                && a.destination != dest
            {
                continue;
            }
            if let Some(Some(parcel)) = spec.blocks.get(a.block as usize) {
                let frac = a.fraction as f64 / scale_f;
                let routed_tonnes = parcel.tonnes.value() * frac;
                if routed_tonnes > 0.0 {
                    by_period
                        .entry(a.period)
                        .or_default()
                        .push(RefractoryFeedParcel {
                            parcel_id: format!("{}@d{}", parcel.parcel_id, a.destination),
                            tonnes: Qty::new(routed_tonnes),
                            attrs: parcel.attrs,
                        });
                }
            }
        }
        Some(evaluate_period_blends(model.blocks(), spec, &by_period)?)
    } else {
        None
    };

    Ok(PolishedPcpspPlan {
        plan,
        bz_bound_used,
        blend_audit,
    })
}

/// Seal a [`PolishedPcpspPlan`] into an offline-verifiable `FMT-PCERT-1` [`PlanCertificate`].
///
/// # Errors
/// - `FMINE-REF-109` if `polished.blend_audit` failed or certificate metadata is invalid.
/// - `FMINE-REF-207` if independent re-verification of schedule or full-model bound fails.
pub fn certify_bz_pcpsp_plan(
    meta: &PlanCertMetadata,
    model: &PcpspModel,
    polished: &PolishedPcpspPlan,
) -> Result<PlanCertificate, Refusal> {
    if polished
        .blend_audit
        .as_ref()
        .is_some_and(|a| !a.all_periods_satisfied)
    {
        return Err(refuse_domain(
            "certify_bz_pcpsp_plan: blend window audit did not pass",
        ));
    }
    certify_pcpsp_plan(meta, model, &polished.plan)
}
