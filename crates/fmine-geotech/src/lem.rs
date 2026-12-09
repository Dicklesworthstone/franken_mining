//! Determinism: BitwisePortable
//! 2D Limit-Equilibrium slope stability (`BishopSimplified`, `JanbuSimplified`, `Fellenius`,
//! exact closed-form planar metamorphic oracle `GATE-HIGH-01` / `E393`), exact implicit-function
//! Effective-Stress Sensitivity Jacobian `J_u = [∂FoS_s / ∂u_k]` (`BD-318`, §14.5), real-time
//! VWP delta propagation, and drain-hole / piezometer VOI ranking (`GB-39`).

use fmine_core::codec::Encoder;
use fmine_core::det::sin_cos;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, Neutral, Qty};

use crate::cards::{StrengthCardInput, lint_water_basis_for_lem};
use crate::{Degrees, FactorOfSafety, ForcePerMetre, FosPerKpa, PressureKpa};

/// Maximum slices per 2D limit-equilibrium section.
pub const MAX_LEM_SLICES: usize = 512;

/// Maximum piezometer / phreatic control nodes per section.
pub const MAX_PIEZOMETER_NODES: usize = 128;

/// Plan §14.5 linearized delta threshold triggering a full LEM re-solve.
pub const FULL_RESOLVE_DELTA_FOS_THRESHOLD: f64 = 0.02;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Pore-pressure provenance required on every LEM request (`G-HIGH-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PorePressureProvenance {
    /// Live or archived vibrating-wire piezometer evidence stream(s).
    PiezometerEvidence { stream_ids: Vec<String> },
    /// Explicitly attested engineering assumption (e.g. design phreatic surface or `r_u` case).
    AttestedAssumption { attestation_ref: String },
    /// Missing provenance — ALWAYS refused by `G-HIGH-1` (`FMINE-REF-202`).
    Missing,
}

/// 2D limit-equilibrium method (`GATE-HIGH-01`, §14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LemMethod {
    BishopSimplified,
    JanbuSimplified,
    FelleniusOrdinary,
}

/// One vertical slice of a 2D slope-stability section (unit out-of-plane thickness = 1 m).
#[derive(Debug, Clone, PartialEq)]
pub struct SliceSpec {
    /// Horizontal slice width `b_i` (m, > 0).
    pub width_m: Qty<Length>,
    /// Total slice weight `W_i` (kN/m, > 0).
    pub weight_kn_per_m: Qty<ForcePerMetre>,
    /// Slip-base inclination angle `α_i` in degrees (`-80 < α_i < 80`).
    pub base_angle_deg: Qty<Degrees>,
    /// Effective cohesion `c'_i` (kPa, >= 0).
    pub cohesion_kpa: Qty<PressureKpa>,
    /// Effective friction angle `φ'_i` in degrees (`0 <= φ'_i < 65`).
    pub phi_prime_deg: Qty<Degrees>,
    /// Linear interpolation weights `w_ik` from piezometer/phreatic control nodes `k` to slice
    /// base pore pressure `u_i = sum_k w_ik * u_k` (length must match `piezometer_u_kpa.len()`).
    pub piezometer_weights: Vec<Qty<Neutral>>,
}

/// Complete input specification for one 2D LEM section solve + sensitivity Jacobian `J_u`.
#[derive(Debug, Clone, PartialEq)]
pub struct LemSectionInput {
    pub sector_id: String,
    pub method: LemMethod,
    pub pore_pressure_provenance: PorePressureProvenance,
    /// Optional index-derived strength card checked by the water double-count lint (`BD-305`).
    pub strength_card: Option<StrengthCardInput>,
    /// Control-node identifiers `k = 0..K-1`.
    pub piezometer_ids: Vec<String>,
    /// Control-node pore pressures `u_k` (kPa, finite).
    pub piezometer_u_kpa: Vec<Qty<PressureKpa>>,
    /// Vertical slices ordered toe-to-crest.
    pub slices: Vec<SliceSpec>,
}

/// Converged LEM solution carrying FoS, exact implicit sensitivity Jacobian `J_u` (for Bishop
/// simplified), and `INV-002` permanently-false sign-off flags.
#[derive(Debug, Clone, PartialEq)]
pub struct LemSolveReport {
    pub sector_id: String,
    pub method: LemMethod,
    pub fos: Qty<FactorOfSafety>,
    pub iterations: usize,
    pub driving_term: Qty<ForcePerMetre>,
    pub min_m_alpha: Qty<Neutral>,
    /// Control-node IDs corresponding 1-to-1 with `jacobian_dfos_du`.
    pub piezometer_ids: Vec<String>,
    /// Exact `∂FoS / ∂u_k` (per kPa) computed analytically via implicit differentiation (`BD-318`).
    pub jacobian_dfos_du: Vec<Qty<FosPerKpa>>,
    /// Exact `∂FoS / ∂u_k` WITHOUT the implicit `m_α(F)` denominator term (diagnostic comparison).
    pub naive_explicit_dfos_du: Vec<Qty<FosPerKpa>>,
    /// Permanently `false` (`INV-002`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

fn validate_lem_input(input: &LemSectionInput) -> Result<(), Refusal> {
    if input.sector_id.trim().is_empty() {
        return Err(domain_err("lem: sector_id must be non-empty"));
    }
    match &input.pore_pressure_provenance {
        PorePressureProvenance::Missing => {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "G-HIGH-1: slope FoS/PoF requires pore-pressure provenance (piezometer evidence or \
                 an attested assumption); missing pore-pressure provenance refused",
            ));
        }
        PorePressureProvenance::PiezometerEvidence { stream_ids } if stream_ids.is_empty() => {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "G-HIGH-1: PiezometerEvidence provenance must name at least one stream_id",
            ));
        }
        PorePressureProvenance::AttestedAssumption { attestation_ref }
            if attestation_ref.trim().is_empty() =>
        {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "G-HIGH-1: AttestedAssumption provenance must provide a non-empty attestation_ref",
            ));
        }
        _ => {}
    }
    if let Some(card) = &input.strength_card {
        lint_water_basis_for_lem(card)?;
    }
    if input.slices.is_empty() || input.slices.len() > MAX_LEM_SLICES {
        return Err(domain_err(format!(
            "lem: slice count {} must lie in 1..={MAX_LEM_SLICES}",
            input.slices.len()
        )));
    }
    let k_nodes = input.piezometer_u_kpa.len();
    if k_nodes > MAX_PIEZOMETER_NODES || input.piezometer_ids.len() != k_nodes {
        return Err(domain_err(
            "lem: piezometer_ids and piezometer_u_kpa must match length and be <= 128",
        ));
    }
    for &u in &input.piezometer_u_kpa {
        if !u.value().is_finite() {
            return Err(domain_err("lem: piezometer_u_kpa must be finite"));
        }
    }
    for (idx, s) in input.slices.iter().enumerate() {
        let width_m = s.width_m.value();
        let weight_kn_per_m = s.weight_kn_per_m.value();
        let base_angle_deg = s.base_angle_deg.value();
        let cohesion_kpa = s.cohesion_kpa.value();
        let phi_prime_deg = s.phi_prime_deg.value();
        if !width_m.is_finite() || width_m <= 0.0 {
            return Err(domain_err(format!("lem: slice {idx} width_m must be > 0")));
        }
        if !weight_kn_per_m.is_finite() || weight_kn_per_m <= 0.0 {
            return Err(domain_err(format!(
                "lem: slice {idx} weight_kn_per_m must be > 0"
            )));
        }
        if !base_angle_deg.is_finite() || base_angle_deg <= -80.0 || base_angle_deg >= 80.0 {
            return Err(domain_err(format!(
                "lem: slice {idx} base_angle_deg must lie in (-80, 80)"
            )));
        }
        if !cohesion_kpa.is_finite() || cohesion_kpa < 0.0 {
            return Err(domain_err(format!(
                "lem: slice {idx} cohesion_kpa must be >= 0"
            )));
        }
        if !phi_prime_deg.is_finite() || !(0.0..65.0).contains(&phi_prime_deg) {
            return Err(domain_err(format!(
                "lem: slice {idx} phi_prime_deg must lie in [0, 65)"
            )));
        }
        if s.piezometer_weights.len() != k_nodes {
            return Err(domain_err(format!(
                "lem: slice {idx} piezometer_weights len {} != piezometer count {k_nodes}",
                s.piezometer_weights.len()
            )));
        }
        for &w in &s.piezometer_weights {
            if !w.value().is_finite() {
                return Err(domain_err(format!(
                    "lem: slice {idx} piezometer weight must be finite"
                )));
            }
        }
    }
    Ok(())
}

struct PrecomputedSlice {
    b: f64,
    w: f64,
    sin_a: f64,
    cos_a: f64,
    tan_a: f64,
    c: f64,
    tan_phi: f64,
    u: f64,
    t_i: f64,
}

fn precompute_slices(input: &LemSectionInput) -> Vec<PrecomputedSlice> {
    let deg_to_rad = core::f64::consts::PI / 180.0;
    input
        .slices
        .iter()
        .map(|s| {
            let b = s.width_m.value();
            let w = s.weight_kn_per_m.value();
            let c = s.cohesion_kpa.value();
            let (sin_a, cos_a) = sin_cos(s.base_angle_deg.value() * deg_to_rad);
            let tan_a = sin_a / cos_a;
            let (sin_p, cos_p) = sin_cos(s.phi_prime_deg.value() * deg_to_rad);
            let tan_phi = sin_p / cos_p;
            let u: f64 = s
                .piezometer_weights
                .iter()
                .zip(input.piezometer_u_kpa.iter())
                .map(|(&wik, &uk)| wik.value() * uk.value())
                .sum();
            let t_i = c * b + (w - u * b) * tan_phi;
            PrecomputedSlice {
                b,
                w,
                sin_a,
                cos_a,
                tan_a,
                c,
                tan_phi,
                u,
                t_i,
            }
        })
        .collect()
}

/// Solve a 2D LEM section (`BishopSimplified`, `JanbuSimplified`, or `FelleniusOrdinary`) and
/// emit the exact analytical pore-pressure sensitivity Jacobian `J_u = [∂FoS / ∂u_k]` (`BD-318`).
pub fn solve_lem_section(input: &LemSectionInput) -> Result<LemSolveReport, Refusal> {
    validate_lem_input(input)?;
    let slices = precompute_slices(input);
    let k_nodes = input.piezometer_u_kpa.len();

    let (fos, iterations, driving_term, min_m_alpha, jacobian_dfos_du, naive_explicit_dfos_du) =
        match input.method {
            LemMethod::FelleniusOrdinary => {
                let driving: f64 = slices.iter().map(|s| s.w * s.sin_a).sum();
                if !driving.is_finite() || driving <= 1e-12 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Fellenius driving force sum(W sin alpha) must be strictly positive",
                    ));
                }
                let resisting: f64 = slices
                    .iter()
                    .map(|s| {
                        let ell = s.b / s.cos_a;
                        s.c * ell + (s.w * s.cos_a - s.u * ell) * s.tan_phi
                    })
                    .sum();
                let f = resisting / driving;
                if !f.is_finite() || f <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Fellenius FoS is non-positive or non-finite",
                    ));
                }
                let mut jac = vec![0.0_f64; k_nodes];
                for (i, s) in slices.iter().enumerate() {
                    let ell = s.b / s.cos_a;
                    for (k, slot) in jac.iter_mut().enumerate() {
                        *slot += -input.slices[i].piezometer_weights[k].value() * ell * s.tan_phi
                            / driving;
                    }
                }
                (f, 1, driving, 1.0, jac.clone(), jac)
            }
            LemMethod::BishopSimplified => {
                let driving: f64 = slices.iter().map(|s| s.w * s.sin_a).sum();
                if !driving.is_finite() || driving <= 1e-12 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Bishop driving term sum(W sin alpha) must be strictly positive",
                    ));
                }
                let mut f = 1.5_f64;
                let mut converged_iter = 0usize;
                let mut converged = false;
                for iter in 1..=200 {
                    let mut sum_res = 0.0_f64;
                    let mut sum_dres_df = 0.0_f64;
                    for s in &slices {
                        let m_a = s.cos_a + (s.sin_a * s.tan_phi) / f;
                        if !m_a.is_finite() || m_a <= 1e-6 {
                            return Err(Refusal::new(
                                RefusalCode::NumericalCertificateFailed207,
                                format!(
                                    "Bishop m_alpha became non-positive ({m_a:.4}) at iter {iter}"
                                ),
                            ));
                        }
                        sum_res += s.t_i / m_a;
                        sum_dres_df += s.t_i * s.sin_a * s.tan_phi / (f * f * m_a * m_a);
                    }
                    // Newton step on g(F) = F * driving - sum(T_i / m_alpha,i) = 0.
                    let g = f * driving - sum_res;
                    let dg = driving - sum_dres_df;
                    let f_next = if dg.is_finite() && dg.abs() > 1e-12 {
                        let cand = f - g / dg;
                        if cand.is_finite() && cand > 0.05 {
                            cand
                        } else {
                            sum_res / driving
                        }
                    } else {
                        sum_res / driving
                    };
                    if !f_next.is_finite() || f_next <= 0.0 {
                        return Err(Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "Bishop iteration diverged to non-positive FoS",
                        ));
                    }
                    let diff = (f_next - f).abs();
                    f = f_next;
                    converged_iter = iter;
                    if diff <= 1e-13 * f.max(1.0) {
                        converged = true;
                        break;
                    }
                }
                if !converged {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Bishop simplified iteration did not converge within 200 iterations",
                    ));
                }
                // Re-evaluate final m_alpha and exact implicit Jacobian (plan §14.5 line 2149):
                // ∂F/∂u_k = -[Σ w_ik b_i tan φ'_i / m_α,i]
                //           / [Σ W_i sin α_i - Σ T_i sin α_i tan φ'_i / (F² m_α,i²)].
                let mut min_ma = f64::INFINITY;
                let mut implicit_correction = 0.0_f64;
                let mut numerators = vec![0.0_f64; k_nodes];
                for (i, s) in slices.iter().enumerate() {
                    let m_a = s.cos_a + (s.sin_a * s.tan_phi) / f;
                    if m_a < min_ma {
                        min_ma = m_a;
                    }
                    implicit_correction += s.t_i * s.sin_a * s.tan_phi / (f * f * m_a * m_a);
                    for (k, num_k) in numerators.iter_mut().enumerate() {
                        *num_k +=
                            -input.slices[i].piezometer_weights[k].value() * s.b * s.tan_phi / m_a;
                    }
                }
                let denom_implicit = driving - implicit_correction;
                if !denom_implicit.is_finite() || denom_implicit.abs() <= 1e-12 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Bishop implicit Jacobian denominator became singular",
                    ));
                }
                let jac: Vec<f64> = numerators.iter().map(|&n| n / denom_implicit).collect();
                let naive: Vec<f64> = numerators.iter().map(|&n| n / driving).collect();
                (f, converged_iter, driving, min_ma, jac, naive)
            }
            LemMethod::JanbuSimplified => {
                let driving: f64 = slices.iter().map(|s| s.w * s.tan_a).sum();
                if !driving.is_finite() || driving <= 1e-12 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Janbu driving term sum(W tan alpha) must be strictly positive",
                    ));
                }
                let mut f = 1.5_f64;
                let mut converged_iter = 0usize;
                let mut converged = false;
                for iter in 1..=200 {
                    let mut sum_res = 0.0_f64;
                    let mut sum_dres_df = 0.0_f64;
                    for s in &slices {
                        let m_a = s.cos_a + (s.sin_a * s.tan_phi) / f;
                        let n_a = s.cos_a * m_a;
                        if !n_a.is_finite() || n_a <= 1e-6 {
                            return Err(Refusal::new(
                                RefusalCode::NumericalCertificateFailed207,
                                format!(
                                    "Janbu n_alpha became non-positive ({n_a:.4}) at iter {iter}"
                                ),
                            ));
                        }
                        sum_res += s.t_i / n_a;
                        sum_dres_df += s.t_i * s.cos_a * s.sin_a * s.tan_phi / (f * f * n_a * n_a);
                    }
                    let g = f * driving - sum_res;
                    let dg = driving - sum_dres_df;
                    let f_next = if dg.is_finite() && dg.abs() > 1e-12 {
                        let cand = f - g / dg;
                        if cand.is_finite() && cand > 0.05 {
                            cand
                        } else {
                            sum_res / driving
                        }
                    } else {
                        sum_res / driving
                    };
                    if !f_next.is_finite() || f_next <= 0.0 {
                        return Err(Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "Janbu iteration diverged to non-positive FoS",
                        ));
                    }
                    let diff = (f_next - f).abs();
                    f = f_next;
                    converged_iter = iter;
                    if diff <= 1e-13 * f.max(1.0) {
                        converged = true;
                        break;
                    }
                }
                if !converged {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Janbu simplified iteration did not converge within 200 iterations",
                    ));
                }
                let mut min_ma = f64::INFINITY;
                let mut implicit_correction = 0.0_f64;
                let mut numerators = vec![0.0_f64; k_nodes];
                for (i, s) in slices.iter().enumerate() {
                    let m_a = s.cos_a + (s.sin_a * s.tan_phi) / f;
                    let n_a = s.cos_a * m_a;
                    if m_a < min_ma {
                        min_ma = m_a;
                    }
                    implicit_correction +=
                        s.t_i * s.cos_a * s.sin_a * s.tan_phi / (f * f * n_a * n_a);
                    for (k, num_k) in numerators.iter_mut().enumerate() {
                        *num_k +=
                            -input.slices[i].piezometer_weights[k].value() * s.b * s.tan_phi / n_a;
                    }
                }
                let denom_implicit = driving - implicit_correction;
                if !denom_implicit.is_finite() || denom_implicit.abs() <= 1e-12 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "Janbu implicit Jacobian denominator became singular",
                    ));
                }
                let jac: Vec<f64> = numerators.iter().map(|&n| n / denom_implicit).collect();
                let naive: Vec<f64> = numerators.iter().map(|&n| n / driving).collect();
                (f, converged_iter, driving, min_ma, jac, naive)
            }
        };

    let mut enc = Encoder::new_frame(*b"HLEM", 1);
    enc.put_str(&input.sector_id);
    enc.put_u8(match input.method {
        LemMethod::BishopSimplified => 1,
        LemMethod::JanbuSimplified => 2,
        LemMethod::FelleniusOrdinary => 3,
    });
    enc.put_u64(fos.to_bits());
    enc.put_u64(jacobian_dfos_du.len() as u64);
    for &j in &jacobian_dfos_du {
        enc.put_u64(j.to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(LemSolveReport {
        sector_id: input.sector_id.clone(),
        method: input.method,
        fos: Qty::new(fos),
        iterations,
        driving_term: Qty::new(driving_term),
        min_m_alpha: Qty::new(min_m_alpha),
        piezometer_ids: input.piezometer_ids.clone(),
        jacobian_dfos_du: jacobian_dfos_du.into_iter().map(Qty::new).collect(),
        naive_explicit_dfos_du: naive_explicit_dfos_du.into_iter().map(Qty::new).collect(),
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

/// Exact analytical closed-form planar-slide oracle (`GATE-HIGH-01`, `E393`):
/// `FoS = (c' * A + (W * cos alpha - U) * tan phi') / (W * sin alpha)`.
pub fn solve_planar_closed_form(input: &LemSectionInput) -> Result<Qty<FactorOfSafety>, Refusal> {
    validate_lem_input(input)?;
    let slices = precompute_slices(input);
    let alpha0 = input.slices[0].base_angle_deg.value();
    let c0 = input.slices[0].cohesion_kpa.value();
    let phi0 = input.slices[0].phi_prime_deg.value();
    for s in &input.slices[1..] {
        if (s.base_angle_deg.value() - alpha0).abs() > 1e-12
            || (s.cohesion_kpa.value() - c0).abs() > 1e-12
            || (s.phi_prime_deg.value() - phi0).abs() > 1e-12
        {
            return Err(domain_err(
                "planar closed-form oracle requires uniform base_angle_deg, cohesion_kpa, and phi_prime_deg",
            ));
        }
    }
    let sin_a = slices[0].sin_a;
    let cos_a = slices[0].cos_a;
    let tan_phi = slices[0].tan_phi;
    let total_w: f64 = slices.iter().map(|s| s.w).sum();
    let total_area: f64 = slices.iter().map(|s| s.b / cos_a).sum();
    let total_u_force: f64 = slices.iter().map(|s| s.u * (s.b / cos_a)).sum();
    let driving = total_w * sin_a;
    if driving <= 1e-12 {
        return Err(domain_err(
            "planar closed-form oracle requires sin(alpha) > 0",
        ));
    }
    Ok(Qty::new(
        (c0 * total_area + (total_w * cos_a - total_u_force) * tan_phi) / driving,
    ))
}

/// Real-time VWP pore-pressure delta input propagated via `J_u` (`BD-318`, §14.5).
#[derive(Debug, Clone, PartialEq)]
pub struct VwpDeltaInput {
    pub baseline: LemSolveReport,
    /// Pore-pressure changes `Δu_k` (kPa) aligned 1-to-1 with `baseline.piezometer_ids`.
    pub delta_u_kpa: Vec<Qty<PressureKpa>>,
}

/// Linearized FoS update from VWP deltas with automatic full-re-solve trigger when `|ΔFoS| > 0.02`.
#[derive(Debug, Clone, PartialEq)]
pub struct VwpDeltaPropagation {
    pub sector_id: String,
    pub baseline_fos: Qty<FactorOfSafety>,
    pub linearized_delta_fos: Qty<FactorOfSafety>,
    pub linearized_fos: Qty<FactorOfSafety>,
    /// True whenever `|linearized_delta_fos| > 0.02` (`FULL_RESOLVE_DELTA_FOS_THRESHOLD`, §14.5).
    pub requires_full_resolve: bool,
    pub geotechnical_signoff: bool,
}

/// Propagate real-time VWP deltas through `J_u`: `ΔFoS_s = Σ_k J_{u,k} Δu_k` (`BD-318`, §14.5).
pub fn propagate_vwp_deltas(input: &VwpDeltaInput) -> Result<VwpDeltaPropagation, Refusal> {
    if input.delta_u_kpa.len() != input.baseline.jacobian_dfos_du.len() {
        return Err(domain_err(
            "vwp propagation: delta_u_kpa length must match baseline Jacobian length",
        ));
    }
    let mut delta_fos = 0.0_f64;
    for (&jk, &duk) in input
        .baseline
        .jacobian_dfos_du
        .iter()
        .zip(input.delta_u_kpa.iter())
    {
        let du = duk.value();
        if !du.is_finite() {
            return Err(domain_err("vwp propagation: delta_u_kpa must be finite"));
        }
        delta_fos += jk.value() * du;
    }
    let linearized_fos = input.baseline.fos.value() + delta_fos;
    Ok(VwpDeltaPropagation {
        sector_id: input.baseline.sector_id.clone(),
        baseline_fos: input.baseline.fos,
        linearized_delta_fos: Qty::new(delta_fos),
        linearized_fos: Qty::new(linearized_fos),
        requires_full_resolve: delta_fos.abs() > FULL_RESOLVE_DELTA_FOS_THRESHOLD,
        geotechnical_signoff: false,
    })
}

/// Uncertainty specification for one piezometer/drain node for `GB-39` VOI ranking (§14.5).
#[derive(Debug, Clone, PartialEq)]
pub struct PiezometerUncertainty {
    pub baseline: LemSolveReport,
    /// Standard deviation `σ_{u,k}` (kPa, >= 0) aligned 1-to-1 with `baseline.piezometer_ids`.
    pub sigma_u_kpa: Vec<Qty<PressureKpa>>,
}

/// Ranked drain-hole / replacement-piezometer target ordered by descending `|J_{u,k}| * σ_{u,k}`.
#[derive(Debug, Clone, PartialEq)]
pub struct DrainVoiRank {
    pub piezometer_id: String,
    pub jacobian_dfos_du: Qty<FosPerKpa>,
    pub sigma_u_kpa: Qty<PressureKpa>,
    pub fos_uncertainty_contribution: Qty<FactorOfSafety>,
}

/// Rank drain holes and replacement piezometers by `|J_{u,k}| * σ_{u,k}` (`BD-318`, §14.5, `GB-39`).
pub fn rank_drain_and_piezometer_voi(
    input: &PiezometerUncertainty,
) -> Result<Vec<DrainVoiRank>, Refusal> {
    if input.sigma_u_kpa.len() != input.baseline.jacobian_dfos_du.len() {
        return Err(domain_err(
            "drain VOI ranking: sigma_u_kpa length must match baseline Jacobian length",
        ));
    }
    let mut rows = Vec::with_capacity(input.sigma_u_kpa.len());
    for ((id, &jk), &sig) in input
        .baseline
        .piezometer_ids
        .iter()
        .zip(input.baseline.jacobian_dfos_du.iter())
        .zip(input.sigma_u_kpa.iter())
    {
        let sig_val = sig.value();
        if !sig_val.is_finite() || sig_val < 0.0 {
            return Err(domain_err(
                "drain VOI ranking: sigma_u_kpa must be finite and non-negative",
            ));
        }
        rows.push(DrainVoiRank {
            piezometer_id: id.clone(),
            jacobian_dfos_du: jk,
            sigma_u_kpa: sig,
            fos_uncertainty_contribution: Qty::new(jk.value().abs() * sig_val),
        });
    }
    rows.sort_by(|a, b| {
        b.fos_uncertainty_contribution
            .value()
            .total_cmp(&a.fos_uncertainty_contribution.value())
            .then_with(|| a.piezometer_id.cmp(&b.piezometer_id))
    });
    Ok(rows)
}
