//! Determinism: BitwisePortable
//! Coupled General Limit Equilibrium (`GLE`: Morgenstern–Price & Spencer) slope stability solver
//! with exact analytical Implicit Function Theorem (`IFT`) pore-pressure sensitivity Jacobian
//! `J_u = ∂(FoS, λ)/∂u = −(∂R / ∂(FoS, λ))⁻¹ (∂R / ∂u)` (`NB-23.1` / `bd-s7mp.1`, plan §14).
//!
//! # Physics & Sign Convention
//! - Slices `i = 0..n-1` are ordered from toe (`x_min`) to crest (`x_max`) with sliding down-left.
//! - Base inclination `α_i ∈ (-80°, 80°)` is positive when the slip base rises from toe to crest.
//! - Interior interface `i` (between slice `i` on the left and slice `i + 1` on the right, for
//!   `i = 0..n-2`) carries horizontal interslice thrust `E_{i+1}` (positive in compression) and
//!   vertical interslice shear `X_{i+1} = λ · f(x_{i+1}) · E_{i+1}`, with free boundaries
//!   `E_0 = X_0 = E_n = X_n = 0`.
//! - Global equilibrium solves the coupled 2×2 nonlinear system
//!   `R_f(FoS, λ) = E_n(FoS, λ) = 0` (exact force balance across all slices) and
//!   `R_m(FoS, λ) = Σ_i (M_{W,i} + M_{N,i} + M_{S,i}) = 0` (global moment balance about `(x_c, y_c)`),
//!   guaranteeing exact horizontal, vertical, and moment equilibrium on every individual slice.
//! - Physically inadmissible solutions (negative base effective normal force `N'_i < 0` or
//!   interslice line-of-thrust outside the declared slice envelope) are refused with
//!   `FMINE-REF-109`; singular or non-convergent solves are refused with `FMINE-REF-207`.
//! - All outputs permanently carry `geotechnical_signoff = false`,
//!   `regulatory_compliance_claim = false`, and `execution_authorized = false` (`INV-002`).

use fmine_core::codec::Encoder;
use fmine_core::det::{atan2, sin_cos, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, Neutral, Qty};

use crate::cards::{StrengthCardInput, lint_water_basis_for_lem};
use crate::lem::{MAX_LEM_SLICES, MAX_PIEZOMETER_NODES, PorePressureProvenance};
use crate::{
    Degrees, FactorOfSafety, ForcePerMetre, FosPerKpa, IntersliceLambda, LambdaPerKpa,
    MomentPerMetre, PressureKpa, ThrustHeightRatio, UnitWeightKnPerM3,
};

/// Maximum damped Newton–Raphson iterations per starting point for coupled `(FoS, λ)` equilibrium.
pub const MAX_GLE_ITERATIONS: usize = 80;

/// Relative thrust threshold below which an interface is treated as unloaded when checking the
/// line-of-thrust ratio `η = (y_t - y_base) / H`.
const MIN_SIGNIFICANT_THRUST_RATIO: f64 = 1e-4;

/// Numerical tolerance for middle-third thrust-line admissibility (`1/3 ± tol` .. `2/3 ± tol`).
const THRUST_LINE_TOL: f64 = 1e-6;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn numeric_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, msg.into())
}

/// Interslice shear-to-normal scaling function `f(x)` in `X_i = λ · f(x_i) · E_i`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntersliceFunction {
    /// Spencer (1967): constant interslice force inclination `f(x) = 1`, so `λ = tan θ`.
    Constant,
    /// Morgenstern–Price (1965): half-sine `f(x) = sin(π · (x − x_min) / (x_max − x_min))`.
    HalfSine,
}

/// Physical admissibility policy enforced on the solved interslice line of thrust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrustLinePolicy {
    /// Strict no-tension middle-third rule (`1/3 <= η_i <= 2/3` and `E_i >= 0` at every loaded
    /// interior interface). Violations refuse with `FMINE-REF-109`.
    MiddleThird,
    /// Line of thrust must remain strictly inside the slice body (`0 <= η_i <= 1` at every loaded
    /// interior interface, allowing cohesive crest unloading while forbidding excursions outside
    /// the slope mass). Violations refuse with `FMINE-REF-109`.
    WithinSlice,
}

/// One vertical slice of a 2D General Limit Equilibrium section (unit out-of-plane thickness).
#[derive(Debug, Clone, PartialEq)]
pub struct GleSliceSpec {
    /// Horizontal x-coordinate of slice midpoint `x_i` (m).
    pub x_mid_m: Qty<Length>,
    /// Horizontal slice width `b_i` (m, > 0).
    pub width_m: Qty<Length>,
    /// Elevation of the slip-surface base midpoint `y_{b,i}` (m).
    pub y_base_m: Qty<Length>,
    /// Vertical slice height at midpoint `h_i = y_{top,i} - y_{b,i}` (m, > 0).
    pub height_m: Qty<Length>,
    /// Vertical interface height at right boundary `H_i` (m, >= 0; may be 0 at final crest node).
    pub right_interface_height_m: Qty<Length>,
    /// Total slice weight `W_i` (kN/m, > 0).
    pub weight_kn_per_m: Qty<ForcePerMetre>,
    /// Slip-base inclination angle `α_i` in degrees (`-80 < α_i < 80`).
    pub base_angle_deg: Qty<Degrees>,
    /// Effective cohesion `c'_i` (kPa, >= 0).
    pub cohesion_kpa: Qty<PressureKpa>,
    /// Effective friction angle `φ'_i` in degrees (`0 <= φ'_i < 65`).
    pub phi_prime_deg: Qty<Degrees>,
    /// Linear interpolation weights `w_ik` mapping control-node pore pressures `u_k` to `u_i`.
    pub piezometer_weights: Vec<Qty<Neutral>>,
}

/// Input specification for a coupled 2D GLE (`Spencer` / `Morgenstern–Price`) solve.
#[derive(Debug, Clone, PartialEq)]
pub struct GleSectionInput {
    pub sector_id: String,
    pub interslice_function: IntersliceFunction,
    pub thrust_line_policy: ThrustLinePolicy,
    pub pore_pressure_provenance: PorePressureProvenance,
    /// Optional index-derived strength card checked by the water double-count lint (`BD-305`).
    pub strength_card: Option<StrengthCardInput>,
    /// Arbitrary moment reference point `(x_c, y_c)` (m). Converged `(FoS, λ)` is invariant to
    /// `(x_c, y_c)` because global horizontal and vertical forces sum to zero.
    pub moment_center_x_m: Qty<Length>,
    pub moment_center_y_m: Qty<Length>,
    /// Control-node identifiers `k = 0..K-1`.
    pub piezometer_ids: Vec<String>,
    /// Control-node pore pressures `u_k` (kPa, finite).
    pub piezometer_u_kpa: Vec<Qty<PressureKpa>>,
    /// Vertical slices ordered toe-to-crest.
    pub slices: Vec<GleSliceSpec>,
}

/// Per-slice equilibrium diagnostic emitted by the converged GLE solver.
#[derive(Debug, Clone, PartialEq)]
pub struct GleSliceForceReport {
    pub slice_index: usize,
    pub base_normal_total_kn_per_m: Qty<ForcePerMetre>,
    pub base_normal_effective_kn_per_m: Qty<ForcePerMetre>,
    pub base_shear_mobilized_kn_per_m: Qty<ForcePerMetre>,
    pub right_interslice_e_kn_per_m: Qty<ForcePerMetre>,
    pub right_interslice_x_kn_per_m: Qty<ForcePerMetre>,
    /// Relative height `η_i = (y_{t,i} - y_{b,i}^int) / H_i` of the line of thrust at the right
    /// interface, if loaded (`E_i > 1e-4 max |E|`) and `H_i > 0`.
    pub right_thrust_line_ratio: Option<Qty<ThrustHeightRatio>>,
    pub m_alpha: Qty<Neutral>,
}

/// Converged coupled GLE solution with exact analytical IFT pore-pressure Jacobian `J_u` and
/// permanently-false `INV-002` sign-off flags.
#[derive(Debug, Clone, PartialEq)]
pub struct GleSolveReport {
    pub sector_id: String,
    pub interslice_function: IntersliceFunction,
    pub thrust_line_policy: ThrustLinePolicy,
    pub fos: Qty<FactorOfSafety>,
    pub lambda: Qty<IntersliceLambda>,
    pub iterations: usize,
    pub force_residual_kn_per_m: Qty<ForcePerMetre>,
    pub moment_residual_knm_per_m: Qty<MomentPerMetre>,
    pub min_m_alpha: Qty<Neutral>,
    pub min_effective_normal_kn_per_m: Qty<ForcePerMetre>,
    pub min_thrust_line_ratio: Option<Qty<ThrustHeightRatio>>,
    pub max_thrust_line_ratio: Option<Qty<ThrustHeightRatio>>,
    pub piezometer_ids: Vec<String>,
    /// Exact analytical `∂FoS / ∂u_k` via Implicit Function Theorem (`1 / kPa`).
    pub jacobian_dfos_du: Vec<Qty<FosPerKpa>>,
    /// Exact analytical `∂λ / ∂u_k` via Implicit Function Theorem (`1 / kPa`).
    pub jacobian_dlambda_du: Vec<Qty<LambdaPerKpa>>,
    pub slice_forces: Vec<GleSliceForceReport>,
    /// Permanently `false` (`INV-002`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    /// Permanently `false` (`INV-002`).
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// One node along a 2D slope-and-slip polyline `(x, y_surface, y_slip)` with material parameters
/// for the segment starting at this node (used to construct exact GLE slice inputs from benchmark
/// geometry).
#[derive(Debug, Clone, PartialEq)]
pub struct PolylineSliceStation {
    pub x_m: Qty<Length>,
    pub y_surface_m: Qty<Length>,
    pub y_slip_m: Qty<Length>,
}

/// Material and pore-pressure parameters for a slice segment built from polyline geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentMaterial {
    pub unit_weight_kn_per_m3: Qty<UnitWeightKnPerM3>,
    pub cohesion_kpa: Qty<PressureKpa>,
    pub phi_prime_deg: Qty<Degrees>,
    /// Linear weights from section control piezometers to this segment's base pore pressure.
    pub piezometer_weights: Vec<Qty<Neutral>>,
}

/// Construct contiguous vertical `GleSliceSpec` slices directly from `n + 1` polyline stations
/// `(x_j, y_surface_j, y_slip_j)` and `n` segment materials (`BitwisePortable`).
pub fn build_gle_slices_from_polyline(
    stations: &[PolylineSliceStation],
    materials: &[SegmentMaterial],
) -> Result<Vec<GleSliceSpec>, Refusal> {
    if stations.len() < 2 || stations.len() - 1 != materials.len() {
        return Err(domain_err(
            "gle polyline builder: stations.len() must equal materials.len() + 1 and be >= 2",
        ));
    }
    let n = materials.len();
    if n > MAX_LEM_SLICES {
        return Err(domain_err(format!(
            "gle polyline builder: slice count {n} exceeds MAX_LEM_SLICES ({MAX_LEM_SLICES})"
        )));
    }
    let rad_to_deg = 180.0 / core::f64::consts::PI;
    let mut slices = Vec::with_capacity(n);
    for i in 0..n {
        let s0 = &stations[i];
        let s1 = &stations[i + 1];
        let mat = &materials[i];
        let x0 = s0.x_m.value();
        let x1 = s1.x_m.value();
        let ys0 = s0.y_surface_m.value();
        let ys1 = s1.y_surface_m.value();
        let yb0 = s0.y_slip_m.value();
        let yb1 = s1.y_slip_m.value();
        let gamma = mat.unit_weight_kn_per_m3.value();
        if ![x0, x1, ys0, ys1, yb0, yb1, gamma]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(domain_err(format!(
                "gle polyline builder: non-finite geometry or unit weight at slice {i}"
            )));
        }
        let b = x1 - x0;
        if b <= 0.0 {
            return Err(domain_err(format!(
                "gle polyline builder: x must strictly increase at slice {i}"
            )));
        }
        let h0 = ys0 - yb0;
        let h1 = ys1 - yb1;
        if h0 < -1e-9 || h1 < -1e-9 {
            return Err(domain_err(format!(
                "gle polyline builder: slip surface exceeds ground surface at slice {i}"
            )));
        }
        let h_mid = 0.5 * (h0.max(0.0) + h1.max(0.0));
        if h_mid <= 1e-9 || gamma <= 0.0 {
            return Err(domain_err(format!(
                "gle polyline builder: slice {i} must have positive height and unit weight"
            )));
        }
        let area = b * h_mid;
        let weight = gamma * area;
        let alpha_deg = atan2(yb1 - yb0, b) * rad_to_deg;
        slices.push(GleSliceSpec {
            x_mid_m: Qty::new(0.5 * (x0 + x1)),
            width_m: Qty::new(b),
            y_base_m: Qty::new(0.5 * (yb0 + yb1)),
            height_m: Qty::new(h_mid),
            right_interface_height_m: Qty::new(h1.max(0.0)),
            weight_kn_per_m: Qty::new(weight),
            base_angle_deg: Qty::new(alpha_deg),
            cohesion_kpa: mat.cohesion_kpa,
            phi_prime_deg: mat.phi_prime_deg,
            piezometer_weights: mat.piezometer_weights.clone(),
        });
    }
    Ok(slices)
}

fn validate_gle_input(input: &GleSectionInput) -> Result<(), Refusal> {
    if input.sector_id.trim().is_empty() {
        return Err(domain_err("gle: sector_id must be non-empty"));
    }
    match &input.pore_pressure_provenance {
        PorePressureProvenance::Missing => {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "G-HIGH-1: GLE slope FoS requires pore-pressure provenance (piezometer evidence or \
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
            "gle: slice count {} must lie in 1..={MAX_LEM_SLICES}",
            input.slices.len()
        )));
    }
    if !input.moment_center_x_m.value().is_finite() || !input.moment_center_y_m.value().is_finite()
    {
        return Err(domain_err("gle: moment center coordinates must be finite"));
    }
    let k_nodes = input.piezometer_u_kpa.len();
    if k_nodes > MAX_PIEZOMETER_NODES || input.piezometer_ids.len() != k_nodes {
        return Err(domain_err(
            "gle: piezometer_ids and piezometer_u_kpa must match length and be <= 128",
        ));
    }
    for &u in &input.piezometer_u_kpa {
        if !u.value().is_finite() {
            return Err(domain_err("gle: piezometer_u_kpa must be finite"));
        }
    }
    let mut prev_x = f64::NEG_INFINITY;
    for (idx, s) in input.slices.iter().enumerate() {
        let x_mid = s.x_mid_m.value();
        let width_m = s.width_m.value();
        let y_base = s.y_base_m.value();
        let height_m = s.height_m.value();
        let right_h = s.right_interface_height_m.value();
        let weight = s.weight_kn_per_m.value();
        let alpha_deg = s.base_angle_deg.value();
        let cohesion = s.cohesion_kpa.value();
        let phi_deg = s.phi_prime_deg.value();
        if ![
            x_mid, width_m, y_base, height_m, right_h, weight, alpha_deg, cohesion, phi_deg,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err(domain_err(format!("gle: slice {idx} has non-finite field")));
        }
        if width_m <= 0.0 || height_m <= 0.0 || right_h < 0.0 || weight <= 0.0 {
            return Err(domain_err(format!(
                "gle: slice {idx} requires width_m > 0, height_m > 0, right_interface_height_m >= 0, weight > 0"
            )));
        }
        if x_mid <= prev_x {
            return Err(domain_err(format!(
                "gle: slices must be strictly ordered toe-to-crest in x_mid_m at slice {idx}"
            )));
        }
        prev_x = x_mid;
        if alpha_deg <= -80.0 || alpha_deg >= 80.0 {
            return Err(domain_err(format!(
                "gle: slice {idx} base_angle_deg must lie in (-80, 80)"
            )));
        }
        if cohesion < 0.0 || !(0.0..65.0).contains(&phi_deg) {
            return Err(domain_err(format!(
                "gle: slice {idx} requires cohesion >= 0 and phi_prime_deg in [0, 65)"
            )));
        }
        if s.piezometer_weights.len() != k_nodes {
            return Err(domain_err(format!(
                "gle: slice {idx} piezometer_weights len {} != piezometer count {k_nodes}",
                s.piezometer_weights.len()
            )));
        }
        for &w in &s.piezometer_weights {
            if !w.value().is_finite() {
                return Err(domain_err(format!(
                    "gle: slice {idx} piezometer weight must be finite"
                )));
            }
        }
    }
    Ok(())
}

struct PrecomputedGleSlice {
    b: f64,
    y_base: f64,
    right_h: f64,
    w: f64,
    sin_a: f64,
    cos_a: f64,
    tan_a: f64,
    ell: f64,
    c: f64,
    tan_phi: f64,
    u: f64,
    u_force: f64,
    f_left: f64,
    f_right: f64,
    lever_n: f64,
    lever_s: f64,
    moment_w: f64,
}

fn precompute_gle_slices(input: &GleSectionInput) -> Vec<PrecomputedGleSlice> {
    let n = input.slices.len();
    let deg_to_rad = core::f64::consts::PI / 180.0;
    let xc = input.moment_center_x_m.value();
    let yc = input.moment_center_y_m.value();

    let x_min = input.slices[0].x_mid_m.value() - 0.5 * input.slices[0].width_m.value();
    let x_max = input.slices[n - 1].x_mid_m.value() + 0.5 * input.slices[n - 1].width_m.value();
    let span = (x_max - x_min).max(1e-12);

    // Interface shape factors f_int[0..=n]; free boundaries always carry f_int[0] = f_int[n] = 0.
    let mut f_int = vec![0.0_f64; n + 1];
    for (idx, slot) in f_int.iter_mut().enumerate().take(n).skip(1) {
        let x_if =
            input.slices[idx - 1].x_mid_m.value() + 0.5 * input.slices[idx - 1].width_m.value();
        *slot = match input.interslice_function {
            IntersliceFunction::Constant => 1.0,
            IntersliceFunction::HalfSine => {
                let s = ((x_if - x_min) / span).clamp(0.0, 1.0);
                let (sin_v, _) = sin_cos(core::f64::consts::PI * s);
                sin_v.max(0.0)
            }
        };
    }

    input
        .slices
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let b = s.width_m.value();
            let y_base = s.y_base_m.value();
            let w = s.weight_kn_per_m.value();
            let c = s.cohesion_kpa.value();
            let (sin_a, cos_a) = sin_cos(s.base_angle_deg.value() * deg_to_rad);
            let tan_a = sin_a / cos_a;
            let ell = b / cos_a;
            let (sin_p, cos_p) = sin_cos(s.phi_prime_deg.value() * deg_to_rad);
            let tan_phi = sin_p / cos_p;
            let u: f64 = s
                .piezometer_weights
                .iter()
                .zip(input.piezometer_u_kpa.iter())
                .map(|(&wik, &uk)| wik.value() * uk.value())
                .sum();
            let u_force = u * ell;
            let dx = s.x_mid_m.value() - xc;
            let dy = y_base - yc;
            let lever_n = dx * cos_a + dy * sin_a;
            let lever_s = dx * sin_a - dy * cos_a;
            let moment_w = -dx * w;
            PrecomputedGleSlice {
                b,
                y_base,
                right_h: s.right_interface_height_m.value(),
                w,
                sin_a,
                cos_a,
                tan_a,
                ell,
                c,
                tan_phi,
                u,
                u_force,
                f_left: f_int[i],
                f_right: f_int[i + 1],
                lever_n,
                lever_s,
                moment_w,
            }
        })
        .collect()
}

struct GleEvalState {
    r_f: f64,
    r_m: f64,
    drf_df: f64,
    drf_dl: f64,
    drm_df: f64,
    drm_dl: f64,
    min_m_alpha: f64,
    e_right: Vec<f64>,
    x_right: Vec<f64>,
    n_total: Vec<f64>,
    n_eff: Vec<f64>,
    s_mob: Vec<f64>,
    m_alphas: Vec<f64>,
}

/// Evaluate exact `(R_f, R_m)` and their analytical 2×2 Jacobian `∂(R_f, R_m)/∂(F, λ)` in one
/// `O(n)` forward sweep.
fn eval_gle_state(slices: &[PrecomputedGleSlice], f: f64, lambda: f64) -> Option<GleEvalState> {
    if !f.is_finite() || f <= 1e-4 || !lambda.is_finite() {
        return None;
    }
    let n = slices.len();
    let mut e_right = Vec::with_capacity(n);
    let mut x_right = Vec::with_capacity(n);
    let mut n_total = Vec::with_capacity(n);
    let mut n_eff = Vec::with_capacity(n);
    let mut s_mob = Vec::with_capacity(n);
    let mut m_alphas = Vec::with_capacity(n);

    let mut e_prev = 0.0_f64;
    let mut de_prev_df = 0.0_f64;
    let mut de_prev_dl = 0.0_f64;

    let mut r_m = 0.0_f64;
    let mut drm_df = 0.0_f64;
    let mut drm_dl = 0.0_f64;
    let mut min_m_alpha = f64::INFINITY;

    for s in slices {
        let m_a = s.cos_a + (s.sin_a * s.tan_phi) / f;
        if !m_a.is_finite() || m_a <= 1e-6 {
            return None;
        }
        if m_a < min_m_alpha {
            min_m_alpha = m_a;
        }
        let dm_df = -(s.sin_a * s.tan_phi) / (f * f);

        let psi = ((s.cos_a * s.tan_phi) / f - s.sin_a) / m_a;
        let dpsi_df = -s.tan_phi / (f * f * m_a * m_a);

        let q_i = s.c * s.ell + (s.w * s.cos_a - s.u_force) * s.tan_phi;
        let r0_num = q_i / f - s.w * s.sin_a;
        let r0 = r0_num / m_a;
        let dr0_df = (-(q_i / (f * f)) * m_a - r0_num * dm_df) / (m_a * m_a);

        let a_i = 1.0 - lambda * s.f_right * psi;
        let b_i = 1.0 - lambda * s.f_left * psi;
        if !a_i.is_finite() || a_i.abs() <= 1e-6 {
            return None;
        }

        let da_df = -lambda * s.f_right * dpsi_df;
        let db_df = -lambda * s.f_left * dpsi_df;
        let da_dl = -s.f_right * psi;
        let db_dl = -s.f_left * psi;

        let e_cur = (b_i * e_prev + r0) / a_i;
        let de_cur_df = (b_i * de_prev_df + db_df * e_prev + dr0_df - da_df * e_cur) / a_i;
        let de_cur_dl = (b_i * de_prev_dl + db_dl * e_prev - da_dl * e_cur) / a_i;
        if !e_cur.is_finite() || !de_cur_df.is_finite() || !de_cur_dl.is_finite() {
            return None;
        }

        let x_cur = lambda * s.f_right * e_cur;
        let x_prev = lambda * s.f_left * e_prev;
        let dx_i = x_cur - x_prev;
        let ddx_df = lambda * (s.f_right * de_cur_df - s.f_left * de_prev_df);
        let ddx_dl = (s.f_right * e_cur - s.f_left * e_prev)
            + lambda * (s.f_right * de_cur_dl - s.f_left * de_prev_dl);

        let c_u_term = s.c * s.ell - s.u_force * s.tan_phi;
        let gn = s.w + dx_i - (c_u_term / f) * s.sin_a;
        let n_i = gn / m_a;
        let dgn_df = ddx_df + (c_u_term / (f * f)) * s.sin_a;
        let dn_df = (dgn_df * m_a - gn * dm_df) / (m_a * m_a);
        let dn_dl = ddx_dl / m_a;

        let gs = s.c * s.b + (s.w + dx_i - s.u * s.b) * s.tan_phi;
        let denom_s = f * m_a;
        let s_i = gs / denom_s;
        let ds_df = ((ddx_df * s.tan_phi) * denom_s - gs * s.cos_a) / (denom_s * denom_s);
        let ds_dl = (ddx_dl * s.tan_phi) / denom_s;

        r_m += s.moment_w + s.lever_n * n_i + s.lever_s * s_i;
        drm_df += s.lever_n * dn_df + s.lever_s * ds_df;
        drm_dl += s.lever_n * dn_dl + s.lever_s * ds_dl;

        e_right.push(e_cur);
        x_right.push(x_cur);
        n_total.push(n_i);
        n_eff.push(n_i - s.u_force);
        s_mob.push(s_i);
        m_alphas.push(m_a);

        e_prev = e_cur;
        de_prev_df = de_cur_df;
        de_prev_dl = de_cur_dl;
    }

    Some(GleEvalState {
        r_f: e_prev,
        r_m,
        drf_df: de_prev_df,
        drf_dl: de_prev_dl,
        drm_df,
        drm_dl,
        min_m_alpha,
        e_right,
        x_right,
        n_total,
        n_eff,
        s_mob,
        m_alphas,
    })
}

/// Compute exact analytical pore-pressure sensitivity Jacobian
/// `[∂FoS/∂u_k, ∂λ/∂u_k]ᵀ = −A⁻¹ [∂R_f/∂u_k, ∂R_m/∂u_k]ᵀ` via Implicit Function Theorem.
fn compute_ift_jacobian(
    input: &GleSectionInput,
    slices: &[PrecomputedGleSlice],
    f: f64,
    lambda: f64,
    state: &GleEvalState,
) -> Result<(Vec<f64>, Vec<f64>), Refusal> {
    let k_nodes = input.piezometer_u_kpa.len();
    if k_nodes == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    let det = state.drf_df * state.drm_dl - state.drf_dl * state.drm_df;
    if !det.is_finite() || det.abs() <= 1e-12 {
        return Err(numeric_err(
            "gle: 2x2 equilibrium Jacobian ∂(R_f, R_m)/∂(FoS, λ) is singular at converged point",
        ));
    }
    let inv_det = 1.0 / det;
    let mut dfos_du = Vec::with_capacity(k_nodes);
    let mut dlam_du = Vec::with_capacity(k_nodes);

    for k in 0..k_nodes {
        let mut de_prev_du = 0.0_f64;
        let mut drm_du = 0.0_f64;
        for (i, s) in slices.iter().enumerate() {
            let wik = input.slices[i]
                .piezometer_weights
                .get(k)
                .map_or(0.0, |q| q.value());
            let m_a = state.m_alphas[i];
            let psi = ((s.cos_a * s.tan_phi) / f - s.sin_a) / m_a;
            let a_i = 1.0 - lambda * s.f_right * psi;
            let b_i = 1.0 - lambda * s.f_left * psi;

            let dr0_du = -(wik * s.ell * s.tan_phi) / (f * m_a);
            let de_cur_du = (b_i * de_prev_du + dr0_du) / a_i;
            let ddx_du = lambda * (s.f_right * de_cur_du - s.f_left * de_prev_du);

            let dn_du = (ddx_du + (wik * s.ell * s.tan_phi * s.sin_a) / f) / m_a;
            let ds_du = ((ddx_du - wik * s.b) * s.tan_phi) / (f * m_a);
            drm_du += s.lever_n * dn_du + s.lever_s * ds_du;

            de_prev_du = de_cur_du;
        }
        let drf_du = de_prev_du;
        let df_duk = -(state.drm_dl * drf_du - state.drf_dl * drm_du) * inv_det;
        let dl_duk = -(-state.drm_df * drf_du + state.drf_df * drm_du) * inv_det;
        if !df_duk.is_finite() || !dl_duk.is_finite() {
            return Err(numeric_err(
                "gle: non-finite IFT pore-pressure sensitivity Jacobian entry",
            ));
        }
        dfos_du.push(df_duk);
        dlam_du.push(dl_duk);
    }
    Ok((dfos_du, dlam_du))
}

fn initial_fos_guess(slices: &[PrecomputedGleSlice]) -> f64 {
    let driving: f64 = slices.iter().map(|s| s.w * s.sin_a).sum();
    let resisting: f64 = slices
        .iter()
        .map(|s| s.c * s.ell + (s.w * s.cos_a - s.u_force).max(0.0) * s.tan_phi)
        .sum();
    if driving > 1e-9 && resisting > 1e-9 {
        (resisting / driving).clamp(0.3, 10.0)
    } else {
        1.5
    }
}

fn run_damped_newton(
    slices: &[PrecomputedGleSlice],
    f_init: f64,
    lambda_init: f64,
    force_scale: f64,
    moment_scale: f64,
) -> Option<(f64, f64, usize, GleEvalState)> {
    let mut f = f_init;
    let mut lambda = lambda_init;
    let mut state = eval_gle_state(slices, f, lambda)?;

    for iter in 1..=MAX_GLE_ITERATIONS {
        let rf_norm = state.r_f / force_scale;
        let rm_norm = state.r_m / moment_scale;
        let merit = 0.5 * (rf_norm * rf_norm + rm_norm * rm_norm);
        if rf_norm.abs() <= 1e-13 && rm_norm.abs() <= 1e-13 {
            return Some((f, lambda, iter - 1, state));
        }

        let det = state.drf_df * state.drm_dl - state.drf_dl * state.drm_df;
        if !det.is_finite() || det.abs() <= 1e-14 * force_scale * moment_scale {
            return None;
        }
        let mut step_f = -(state.drm_dl * state.r_f - state.drf_dl * state.r_m) / det;
        let mut step_l = -(-state.drm_df * state.r_f + state.drf_df * state.r_m) / det;
        if !step_f.is_finite() || !step_l.is_finite() {
            return None;
        }

        // Cap per-iteration step size so Newton stays inside the physical branch (F > 0, |λ| bounded).
        let max_df = 0.5 * f.max(0.5);
        let max_dl = 0.5_f64;
        let scale = (step_f.abs() / max_df).max(step_l.abs() / max_dl);
        if scale > 1.0 {
            step_f /= scale;
            step_l /= scale;
        }

        let mut alpha = 1.0_f64;
        let mut accepted = None;
        for _ in 0..24 {
            let f_cand = f + alpha * step_f;
            let l_cand = lambda + alpha * step_l;
            if f_cand > 0.05
                && l_cand.abs() <= 4.0
                && let Some(cand_state) = eval_gle_state(slices, f_cand, l_cand)
            {
                let c_rf = cand_state.r_f / force_scale;
                let c_rm = cand_state.r_m / moment_scale;
                let c_merit = 0.5 * (c_rf * c_rf + c_rm * c_rm);
                if c_merit < merit * (1.0 - 1e-6 * alpha)
                    || (c_rf.abs() <= 1e-13 && c_rm.abs() <= 1e-13)
                {
                    accepted = Some((f_cand, l_cand, cand_state));
                    break;
                }
            }
            alpha *= 0.5;
        }

        let (f_next, l_next, next_state) = accepted?;
        let step_norm = (f_next - f).abs() / f.max(1.0) + (l_next - lambda).abs();
        f = f_next;
        lambda = l_next;
        state = next_state;

        let rf_n = state.r_f / force_scale;
        let rm_n = state.r_m / moment_scale;
        if rf_n.abs() <= 1e-13 && rm_n.abs() <= 1e-13 && step_norm <= 1e-12 {
            return Some((f, lambda, iter, state));
        }
    }

    let rf_n = state.r_f / force_scale;
    let rm_n = state.r_m / moment_scale;
    if rf_n.abs() <= 1e-9 && rm_n.abs() <= 1e-9 {
        Some((f, lambda, MAX_GLE_ITERATIONS, state))
    } else {
        None
    }
}

/// Solve a coupled 2D General Limit Equilibrium (`Spencer` or `Morgenstern–Price`) section,
/// enforce physical admissibility (non-negative effective normal stress and interslice thrust-line
/// bounds), and compute the exact analytical Implicit Function Theorem pore-pressure Jacobian
/// `J_u = ∂(FoS, λ)/∂u` (`NB-23.1` / `bd-s7mp.1`).
pub fn solve_gle_section(input: &GleSectionInput) -> Result<GleSolveReport, Refusal> {
    validate_gle_input(input)?;
    let slices = precompute_gle_slices(input);
    let n = slices.len();

    let total_weight: f64 = slices.iter().map(|s| s.w).sum();
    let total_span: f64 = slices.iter().map(|s| s.b).sum();
    let max_lever: f64 = slices.iter().fold(total_span, |acc, s| {
        acc.max(s.lever_n.abs()).max(s.lever_s.abs())
    });
    let force_scale = total_weight.max(1.0);
    let moment_scale = (total_weight * max_lever.max(1.0)).max(1.0);

    // Pre-check gross hydraulic uplift: if excessive pore pressure drives aggregate zero-interslice
    // shear resistance non-positive, effective normal stresses are physically inadmissible (FMINE-REF-109).
    let aggregate_base_resisting: f64 = slices
        .iter()
        .map(|s| s.c * s.ell + (s.w * s.cos_a - s.u_force) * s.tan_phi)
        .sum();
    let has_positive_pore_pressure = slices.iter().any(|s| s.u_force > 0.0);
    if has_positive_pore_pressure && aggregate_base_resisting <= 0.0 {
        return Err(domain_err(format!(
            "gle: pore pressure exceeds effective normal overburden (aggregate base shear resistance = {aggregate_base_resisting:.4} kN/m <= 0)"
        )));
    }

    // Special case: single slice has no interior interfaces, so λ = 0 decouples and exact planar
    // equilibrium holds directly.
    let (fos, lambda, iterations, state) = if n == 1 {
        let s = &slices[0];
        let driving = s.w * s.sin_a;
        if !driving.is_finite() || driving <= 1e-12 {
            return Err(numeric_err(
                "gle: single-slice driving force W sin(alpha) must be strictly positive",
            ));
        }
        let f_exact = (s.c * s.ell + (s.w * s.cos_a - s.u_force) * s.tan_phi) / driving;
        let st = eval_gle_state(&slices, f_exact, 0.0)
            .ok_or_else(|| numeric_err("gle: single-slice exact equilibrium is singular"))?;
        (f_exact, 0.0, 1, st)
    } else {
        let f0 = initial_fos_guess(&slices);
        let starts: &[(f64, f64)] = &[
            (f0, 0.0),
            (f0, 0.25),
            (f0, -0.15),
            (f0 * 0.85, 0.4),
            (f0 * 1.15, 0.1),
            (1.2, 0.2),
        ];
        let mut solved = None;
        for &(fs, ls) in starts {
            if let Some(res) = run_damped_newton(&slices, fs, ls, force_scale, moment_scale) {
                solved = Some(res);
                break;
            }
        }
        solved.ok_or_else(|| {
            numeric_err(
                "gle: coupled Morgenstern–Price/Spencer Newton–Raphson failed to converge within \
                 80 iterations across deterministic starting points",
            )
        })?
    };

    // Enforce physical admissibility on every slice base: effective normal force N'_i >= 0.
    let mut min_eff_n = f64::INFINITY;
    for (idx, &n_eff_i) in state.n_eff.iter().enumerate() {
        if n_eff_i < min_eff_n {
            min_eff_n = n_eff_i;
        }
        if n_eff_i < -1e-6 * force_scale {
            return Err(domain_err(format!(
                "gle: physically inadmissible negative base effective normal force N'_{idx} = {n_eff_i:.4} kN/m"
            )));
        }
    }

    // Reconstruct exact slice-by-slice interslice line of thrust y_{t,i} from moment equilibrium
    // about each slice's base midpoint:
    //   E_i (y_{t,i} - y_{b,i}) = E_{i-1} (y_{t,i-1} - y_{b,i}) + (b_i / 2) (X_{i-1} + X_i).
    let max_abs_e = state
        .e_right
        .iter()
        .take(n.saturating_sub(1))
        .fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    let thrust_threshold = (MIN_SIGNIFICANT_THRUST_RATIO * max_abs_e).max(1e-9 * force_scale);

    let mut y_thrust_prev = slices[0].y_base;
    let mut e_prev = 0.0_f64;
    let mut x_prev = 0.0_f64;
    let mut thrust_ratios: Vec<Option<f64>> = vec![None; n];
    let mut min_eta = f64::INFINITY;
    let mut max_eta = f64::NEG_INFINITY;

    for i in 0..n.saturating_sub(1) {
        let s = &slices[i];
        let e_cur = state.e_right[i];
        let x_cur = state.x_right[i];
        let moment_rhs = e_prev * (y_thrust_prev - s.y_base) + 0.5 * s.b * (x_prev + x_cur);
        let y_base_if = s.y_base + 0.5 * s.b * s.tan_a;

        if e_cur.abs() > thrust_threshold {
            let y_t = s.y_base + moment_rhs / e_cur;
            y_thrust_prev = y_t;
            if s.right_h > 1e-9 {
                let eta = (y_t - y_base_if) / s.right_h;
                thrust_ratios[i] = Some(eta);
                if eta < min_eta {
                    min_eta = eta;
                }
                if eta > max_eta {
                    max_eta = eta;
                }
                match input.thrust_line_policy {
                    ThrustLinePolicy::MiddleThird => {
                        if e_cur < -1e-6 * force_scale {
                            return Err(domain_err(format!(
                                "gle: tensile interslice thrust E_{i} = {e_cur:.4} kN/m violates MiddleThird policy"
                            )));
                        }
                        if eta < (1.0 / 3.0 - THRUST_LINE_TOL)
                            || eta > (2.0 / 3.0 + THRUST_LINE_TOL)
                        {
                            return Err(domain_err(format!(
                                "gle: interslice line of thrust ratio η_{i} = {eta:.4} lies outside middle-third [1/3, 2/3]"
                            )));
                        }
                    }
                    ThrustLinePolicy::WithinSlice => {
                        if eta < -THRUST_LINE_TOL || eta > 1.0 + THRUST_LINE_TOL {
                            return Err(domain_err(format!(
                                "gle: interslice line of thrust ratio η_{i} = {eta:.4} lies outside slice height [0, 1]"
                            )));
                        }
                    }
                }
            }
        } else {
            y_thrust_prev = y_base_if + 0.5 * s.right_h;
        }
        e_prev = e_cur;
        x_prev = x_cur;
    }

    let (dfos_du, dlam_du) = if n == 1 {
        let s = &slices[0];
        let driving = s.w * s.sin_a;
        let df: Vec<f64> = (0..input.piezometer_u_kpa.len())
            .map(|k| -input.slices[0].piezometer_weights[k].value() * s.ell * s.tan_phi / driving)
            .collect();
        let dl = vec![0.0_f64; input.piezometer_u_kpa.len()];
        (df, dl)
    } else {
        compute_ift_jacobian(input, &slices, fos, lambda, &state)?
    };

    let slice_forces: Vec<GleSliceForceReport> = (0..n)
        .map(|i| GleSliceForceReport {
            slice_index: i,
            base_normal_total_kn_per_m: Qty::new(state.n_total[i]),
            base_normal_effective_kn_per_m: Qty::new(state.n_eff[i]),
            base_shear_mobilized_kn_per_m: Qty::new(state.s_mob[i]),
            right_interslice_e_kn_per_m: Qty::new(state.e_right[i]),
            right_interslice_x_kn_per_m: Qty::new(state.x_right[i]),
            right_thrust_line_ratio: thrust_ratios[i].map(Qty::new),
            m_alpha: Qty::new(state.m_alphas[i]),
        })
        .collect();

    let (min_thrust_line_ratio, max_thrust_line_ratio) = if min_eta.is_finite() {
        (Some(Qty::new(min_eta)), Some(Qty::new(max_eta)))
    } else {
        (None, None)
    };

    #[inline]
    fn canon_bits(v: f64) -> u64 {
        if v == 0.0 {
            0.0_f64.to_bits()
        } else {
            v.to_bits()
        }
    }

    // Canonical BLAKE3 framing (`HGLE` v1).
    let mut enc = Encoder::new_frame(*b"HGLE", 1);
    enc.put_str(&input.sector_id);
    enc.put_u8(match input.interslice_function {
        IntersliceFunction::Constant => 1,
        IntersliceFunction::HalfSine => 2,
    });
    enc.put_u8(match input.thrust_line_policy {
        ThrustLinePolicy::MiddleThird => 1,
        ThrustLinePolicy::WithinSlice => 2,
    });
    enc.put_u64(canon_bits(fos));
    enc.put_u64(canon_bits(lambda));
    enc.put_u64(dfos_du.len() as u64);
    for &j in &dfos_du {
        enc.put_u64(canon_bits(j));
    }
    for &j in &dlam_du {
        enc.put_u64(canon_bits(j));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(GleSolveReport {
        sector_id: input.sector_id.clone(),
        interslice_function: input.interslice_function,
        thrust_line_policy: input.thrust_line_policy,
        fos: Qty::new(fos),
        lambda: Qty::new(lambda),
        iterations,
        force_residual_kn_per_m: Qty::new(state.r_f),
        moment_residual_knm_per_m: Qty::new(state.r_m),
        min_m_alpha: Qty::new(state.min_m_alpha),
        min_effective_normal_kn_per_m: Qty::new(min_eff_n),
        min_thrust_line_ratio,
        max_thrust_line_ratio,
        piezometer_ids: input.piezometer_ids.clone(),
        jacobian_dfos_du: dfos_du.into_iter().map(Qty::new).collect(),
        jacobian_dlambda_du: dlam_du.into_iter().map(Qty::new).collect(),
        slice_forces,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}

/// Build an exact circular-arc slice discretization of a 2D slope defined by toe `(x_toe, y_toe)`,
/// crest `(x_crest, y_crest)`, circle center `(x_c, y_c)`, and radius `R` (`BitwisePortable`).
///
/// The slope surface is flat at `y_toe` for `x <= x_toe`, linear from `(x_toe, y_toe)` to
/// `(x_crest, y_crest)`, and flat at `y_crest` for `x >= x_crest`.
#[allow(clippy::too_many_arguments)]
pub fn build_circular_slope_slices(
    x_toe_m: Qty<Length>,
    y_toe_m: Qty<Length>,
    x_crest_m: Qty<Length>,
    y_crest_m: Qty<Length>,
    center_x_m: Qty<Length>,
    center_y_m: Qty<Length>,
    radius_m: Qty<Length>,
    n_slices: usize,
    unit_weight_kn_per_m3: Qty<UnitWeightKnPerM3>,
    cohesion_kpa: Qty<PressureKpa>,
    phi_prime_deg: Qty<Degrees>,
    ru_piezo_weight: Option<Qty<Neutral>>,
) -> Result<Vec<GleSliceSpec>, Refusal> {
    if n_slices == 0 || n_slices > MAX_LEM_SLICES {
        return Err(domain_err(format!(
            "circular slope builder: n_slices {n_slices} must lie in 1..={MAX_LEM_SLICES}"
        )));
    }
    let xt = x_toe_m.value();
    let yt = y_toe_m.value();
    let xc_crest = x_crest_m.value();
    let yc_crest = y_crest_m.value();
    let cx = center_x_m.value();
    let cy = center_y_m.value();
    let r = radius_m.value();
    let gamma = unit_weight_kn_per_m3.value();
    if ![xt, yt, xc_crest, yc_crest, cx, cy, r, gamma]
        .iter()
        .all(|v| v.is_finite())
        || xc_crest <= xt
        || yc_crest <= yt
        || r <= 0.0
        || gamma <= 0.0
    {
        return Err(domain_err(
            "circular slope builder: invalid slope or circle parameters",
        ));
    }

    let surface_y = |x: f64| -> f64 {
        if x <= xt {
            yt
        } else if x >= xc_crest {
            yc_crest
        } else {
            yt + (yc_crest - yt) * ((x - xt) / (xc_crest - xt))
        }
    };
    let circle_y = |x: f64| -> Option<f64> {
        let dx = x - cx;
        let disc = r * r - dx * dx;
        if disc < 0.0 {
            None
        } else {
            Some(cy - sqrt(disc))
        }
    };

    // Find exact left (entry) and right (exit) intersections of lower circle arc with ground surface.
    let x_lo_search = cx - r * 0.9999;
    let x_hi_search = cx + r * 0.9999;
    let samples = 2000usize;
    let mut x_entry = None;
    let mut x_exit = None;
    let mut prev_x = x_lo_search;
    let mut prev_h = surface_y(prev_x) - circle_y(prev_x).unwrap_or(f64::INFINITY);
    for step in 1..=samples {
        let cur_x = x_lo_search + (x_hi_search - x_lo_search) * (step as f64 / samples as f64);
        let cur_h = surface_y(cur_x) - circle_y(cur_x).unwrap_or(f64::INFINITY);
        if prev_h <= 0.0 && cur_h > 0.0 && x_entry.is_none() {
            // Refine entry root by 50-step bisection.
            let mut a = prev_x;
            let mut b = cur_x;
            for _ in 0..50 {
                let mid = 0.5 * (a + b);
                let hm = surface_y(mid) - circle_y(mid).unwrap_or(f64::INFINITY);
                if hm > 0.0 {
                    b = mid;
                } else {
                    a = mid;
                }
            }
            x_entry = Some(0.5 * (a + b));
        } else if prev_h > 0.0 && cur_h <= 0.0 {
            let mut a = prev_x;
            let mut b = cur_x;
            for _ in 0..50 {
                let mid = 0.5 * (a + b);
                let hm = surface_y(mid) - circle_y(mid).unwrap_or(f64::INFINITY);
                if hm > 0.0 {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            x_exit = Some(0.5 * (a + b));
        }
        prev_x = cur_x;
        prev_h = cur_h;
    }

    let (x0, x1) = match (x_entry, x_exit) {
        (Some(a), Some(b)) if b > a + 1e-6 => (a, b),
        _ => {
            return Err(domain_err(
                "circular slope builder: circle does not intersect slope surface twice",
            ));
        }
    };

    let mut stations = Vec::with_capacity(n_slices + 1);
    for j in 0..=n_slices {
        let x = x0 + (x1 - x0) * (j as f64 / n_slices as f64);
        let ys = surface_y(x);
        let yb = circle_y(x).unwrap_or(ys).min(ys);
        stations.push(PolylineSliceStation {
            x_m: Qty::new(x),
            y_surface_m: Qty::new(ys),
            y_slip_m: Qty::new(yb),
        });
    }
    let mut materials = Vec::with_capacity(n_slices);
    for i in 0..n_slices {
        let h_mid = 0.5
            * ((stations[i].y_surface_m.value() - stations[i].y_slip_m.value())
                + (stations[i + 1].y_surface_m.value() - stations[i + 1].y_slip_m.value()));
        let weights = match ru_piezo_weight {
            // u_i = r_u * gamma * h_mid = (gamma * h_mid * ru_scale) * u_control
            Some(ru_scale) => vec![Qty::new(gamma * h_mid * ru_scale.value())],
            None => Vec::new(),
        };
        materials.push(SegmentMaterial {
            unit_weight_kn_per_m3,
            cohesion_kpa,
            phi_prime_deg,
            piezometer_weights: weights,
        });
    }
    build_gle_slices_from_polyline(&stations, &materials)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lem::{
        LemMethod, LemSectionInput, SliceSpec, solve_lem_section, solve_planar_closed_form,
    };

    fn make_planar_gle(
        alpha_deg: f64,
        c_kpa: f64,
        phi_deg: f64,
        u_kpa: f64,
        n_slices: usize,
        func: IntersliceFunction,
    ) -> GleSectionInput {
        let b = 4.0;
        let rad = alpha_deg * core::f64::consts::PI / 180.0;
        let (sin_a, cos_a) = sin_cos(rad);
        let tan_a = sin_a / cos_a;
        let mut slices = Vec::with_capacity(n_slices);
        for i in 0..n_slices {
            let x_mid = (i as f64 + 0.5) * b;
            let y_base = x_mid * tan_a;
            let h = 10.0;
            slices.push(GleSliceSpec {
                x_mid_m: Qty::new(x_mid),
                width_m: Qty::new(b),
                y_base_m: Qty::new(y_base),
                height_m: Qty::new(h),
                right_interface_height_m: Qty::new(h),
                weight_kn_per_m: Qty::new(20.0 * b * h),
                base_angle_deg: Qty::new(alpha_deg),
                cohesion_kpa: Qty::new(c_kpa),
                phi_prime_deg: Qty::new(phi_deg),
                piezometer_weights: vec![Qty::new(1.0)],
            });
        }
        GleSectionInput {
            sector_id: "PLANAR-METAMORPHIC".to_string(),
            interslice_function: func,
            thrust_line_policy: ThrustLinePolicy::WithinSlice,
            pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
                attestation_ref: "PLANAR-ORACLE-1".to_string(),
            },
            strength_card: None,
            moment_center_x_m: Qty::new(0.0),
            moment_center_y_m: Qty::new(25.0),
            piezometer_ids: vec!["VWP-1".to_string()],
            piezometer_u_kpa: vec![Qty::new(u_kpa)],
            slices,
        }
    }

    #[test]
    fn gle_planar_matches_closed_form_and_bishop_to_1e_10() {
        for func in [IntersliceFunction::Constant, IntersliceFunction::HalfSine] {
            let gle_in = make_planar_gle(32.0, 18.0, 28.0, 25.0, 8, func);
            let gle = solve_gle_section(&gle_in).expect("planar GLE solve");
            let lem_in = LemSectionInput {
                sector_id: gle_in.sector_id.clone(),
                method: LemMethod::BishopSimplified,
                pore_pressure_provenance: gle_in.pore_pressure_provenance.clone(),
                strength_card: None,
                piezometer_ids: gle_in.piezometer_ids.clone(),
                piezometer_u_kpa: gle_in.piezometer_u_kpa.clone(),
                slices: gle_in
                    .slices
                    .iter()
                    .map(|s| SliceSpec {
                        width_m: s.width_m,
                        weight_kn_per_m: s.weight_kn_per_m,
                        base_angle_deg: s.base_angle_deg,
                        cohesion_kpa: s.cohesion_kpa,
                        phi_prime_deg: s.phi_prime_deg,
                        piezometer_weights: s.piezometer_weights.clone(),
                    })
                    .collect(),
            };
            let exact = solve_planar_closed_form(&lem_in).expect("planar exact");
            let bishop = solve_lem_section(&lem_in).expect("bishop");
            assert!(
                (gle.fos.value() - exact.value()).abs() < 1e-10,
                "GLE FoS {} vs planar exact {}",
                gle.fos.value(),
                exact.value()
            );
            assert!((gle.fos.value() - bishop.fos.value()).abs() < 1e-10);
            assert!(!gle.geotechnical_signoff);
            assert!(!gle.regulatory_compliance_claim);
            assert!(!gle.execution_authorized);
        }
    }

    #[test]
    fn gle_moment_center_invariance_and_ift_jacobian_vs_finite_differences() {
        let slices = build_circular_slope_slices(
            Qty::new(0.0),
            Qty::new(0.0),
            Qty::new(20.0),
            Qty::new(10.0),
            Qty::new(7.0),
            Qty::new(16.0),
            Qty::new(17.5),
            20,
            Qty::new(20.0),
            Qty::new(5.0),
            Qty::new(24.0),
            Some(Qty::new(1.0)),
        )
        .expect("circular slices");

        // Split into 2 piezometer zones (toe half vs crest half) to test multi-node IFT Jacobian.
        let n = slices.len();
        let multi_slices: Vec<GleSliceSpec> = slices
            .into_iter()
            .enumerate()
            .map(|(i, mut s)| {
                let w = s.piezometer_weights[0].value();
                let frac = i as f64 / (n - 1) as f64;
                s.piezometer_weights = vec![Qty::new(w * (1.0 - frac)), Qty::new(w * frac)];
                s
            })
            .collect();

        for func in [IntersliceFunction::Constant, IntersliceFunction::HalfSine] {
            let base = GleSectionInput {
                sector_id: "ACADS-IFT-CHECK".to_string(),
                interslice_function: func,
                thrust_line_policy: ThrustLinePolicy::WithinSlice,
                pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
                    stream_ids: vec!["VWP-TOE".to_string(), "VWP-CREST".to_string()],
                },
                strength_card: None,
                moment_center_x_m: Qty::new(7.0),
                moment_center_y_m: Qty::new(16.0),
                piezometer_ids: vec!["VWP-TOE".to_string(), "VWP-CREST".to_string()],
                piezometer_u_kpa: vec![Qty::new(0.20), Qty::new(0.25)],
                slices: multi_slices.clone(),
            };
            let rep = solve_gle_section(&base).expect("GLE base solve");

            // Moment-center invariance theorem: shifting (xc, yc) arbitrarily leaves (FoS, λ) identical.
            let mut shifted = base.clone();
            shifted.moment_center_x_m = Qty::new(144.5);
            shifted.moment_center_y_m = Qty::new(-73.2);
            let rep_shifted = solve_gle_section(&shifted).expect("shifted moment center");
            assert!(
                (rep.fos.value() - rep_shifted.fos.value()).abs() < 1e-11,
                "FoS shifted: {} vs {}",
                rep.fos.value(),
                rep_shifted.fos.value()
            );
            assert!(
                (rep.lambda.value() - rep_shifted.lambda.value()).abs() < 1e-11,
                "lambda shifted: {} vs {}",
                rep.lambda.value(),
                rep_shifted.lambda.value()
            );

            // Centered finite-difference verification of exact IFT Jacobian ∂(FoS, λ)/∂u_k <= 1e-7.
            let eps = 1e-5;
            for k in 0..2 {
                let mut plus = base.clone();
                let mut minus = base.clone();
                plus.piezometer_u_kpa[k] = Qty::new(base.piezometer_u_kpa[k].value() + eps);
                minus.piezometer_u_kpa[k] = Qty::new(base.piezometer_u_kpa[k].value() - eps);
                let rp = solve_gle_section(&plus).expect("plus");
                let rm = solve_gle_section(&minus).expect("minus");
                let fd_f = (rp.fos.value() - rm.fos.value()) / (2.0 * eps);
                let fd_l = (rp.lambda.value() - rm.lambda.value()) / (2.0 * eps);
                let rel_f = (rep.jacobian_dfos_du[k].value() - fd_f).abs() / fd_f.abs().max(1e-6);
                let rel_l =
                    (rep.jacobian_dlambda_du[k].value() - fd_l).abs() / fd_l.abs().max(1e-6);
                assert!(
                    rel_f <= 1e-7,
                    "{func:?} node {k} IFT ∂FoS/∂u_k mismatch: ana={} fd={} rel={rel_f:.3e}",
                    rep.jacobian_dfos_du[k].value(),
                    fd_f
                );
                assert!(
                    rel_l <= 1e-7,
                    "{func:?} node {k} IFT ∂λ/∂u_k mismatch: ana={} fd={} rel={rel_l:.3e}",
                    rep.jacobian_dlambda_du[k].value(),
                    fd_l
                );
            }
        }
    }

    #[test]
    fn gle_refuses_negative_effective_normal_and_middle_third_violation() {
        // Extreme pore pressure driving effective normal stress negative -> FMINE-REF-109.
        let bad_u = make_planar_gle(30.0, 5.0, 25.0, 500.0, 4, IntersliceFunction::HalfSine);
        let err = solve_gle_section(&bad_u).expect_err("must refuse negative N'");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Cohesive circular slip with strict MiddleThird policy where crest thrust exits [1/3, 2/3].
        let slices = build_circular_slope_slices(
            Qty::new(0.0),
            Qty::new(0.0),
            Qty::new(10.0),
            Qty::new(10.0),
            Qty::new(2.0),
            Qty::new(14.0),
            Qty::new(14.5),
            12,
            Qty::new(20.0),
            Qty::new(45.0),
            Qty::new(10.0),
            None,
        )
        .expect("high cohesion slices");
        let strict = GleSectionInput {
            sector_id: "MIDDLE-THIRD-NEGATIVE-CONTROL".to_string(),
            interslice_function: IntersliceFunction::HalfSine,
            thrust_line_policy: ThrustLinePolicy::MiddleThird,
            pore_pressure_provenance: PorePressureProvenance::AttestedAssumption {
                attestation_ref: "DRY-CASE".to_string(),
            },
            strength_card: None,
            moment_center_x_m: Qty::new(2.0),
            moment_center_y_m: Qty::new(14.0),
            piezometer_ids: Vec::new(),
            piezometer_u_kpa: Vec::new(),
            slices,
        };
        let err2 = solve_gle_section(&strict).expect_err("must refuse middle-third excursion");
        assert_eq!(err2.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }
}
