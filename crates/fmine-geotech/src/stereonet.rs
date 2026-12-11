//! Determinism: BitwisePortable
//! 3D Stereographic Kinematic Monte Carlo on the unit sphere `S²` (`NB-23.1` / `bd-s7mp.1`, plan §14).
//!
//! # Directional Distributions & Kinematic Feasibility
//! - **Fisher distribution** on `S²` (`p(n̂) ∝ exp(κ μ̂ · n̂)`, `κ >= 0`): exact closed-form
//!   inverse-CDF sampler (`Fisher 1953`, `Wood 1994`) driven by seeded `Philox4x32-10` streams.
//! - **Bingham distribution** on `S²` (`p(n̂) ∝ exp(-n̂ᵀ A n̂)`, `A = V diag(a₁, a₂, 0) Vᵀ`,
//!   `a₁ >= a₂ >= 0`): exact Angular Central Gaussian (`ACG`) envelope rejection sampler
//!   (`Kent, Ganeiber & Mardia 2013`), unconditionally valid for both bipolar and girdle joint sets.
//! - **3D vector-geometry kinematic tests** (East = `+x`, North = `+y`, Up = `+z`):
//!   - Planar sliding (`ψ₁ > φ_j`, `ψ₁ < ψ_f`, `|wrap(α₁ − α_f)| <= Δα_planar`);
//!   - Wedge sliding (`i = n̂₁ × n̂₂` oriented downward, Markland daylight `î · n̂_f > 0`, plunge `ψ_i > φ_j`);
//!   - Flexural toppling (`Goodman & Bray 1976`: `|wrap((α + 180°) − α_f)| <= Δα_topple`, `ψ >= 90° − ψ_f + φ_j`).
//! - Every emitted probability is explicitly tagged `EvidenceClass::ModelledUncalibrated`
//!   (`calibration_status = "uncalibrated"`), paired with an explicit `uu_flip_margin` (`INV-015`),
//!   and permanently carries `geotechnical_signoff = false`, `regulatory_compliance_claim = false`,
//!   and `execution_authorized = false` (`INV-002`).

use fmine_core::codec::Encoder;
use fmine_core::det::{atan2, exp, ln, sin_cos, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::{Degrees, FisherKappa, Probability};

/// Maximum Monte Carlo samples allowed per stereographic kinematic run.
pub const MAX_STEREONET_SAMPLES: usize = 200_000;

/// Maximum Bingham ACG rejection trials per draw before refusing numerical failure.
const MAX_BINGHAM_REJECTION_TRIALS: usize = 10_000;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn numeric_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, msg.into())
}

/// Plane geological orientation specified by dip `ψ ∈ [0°, 90°]` and dip direction
/// `α ∈ [0°, 360°)` (clockwise from North).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DipOrientation {
    pub dip_deg: Qty<Degrees>,
    pub dip_dir_deg: Qty<Degrees>,
}

/// Unit vector in East (`+x`), North (`+y`), Up (`+z`) coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitVec3 {
    pub east: Qty<Neutral>,
    pub north: Qty<Neutral>,
    pub up: Qty<Neutral>,
}

impl UnitVec3 {
    fn from_raw(x: f64, y: f64, z: f64) -> Self {
        Self {
            east: Qty::new(x),
            north: Qty::new(y),
            up: Qty::new(z),
        }
    }

    fn raw(self) -> [f64; 3] {
        [self.east.value(), self.north.value(), self.up.value()]
    }
}

/// Directional pole distribution on the unit sphere `S²` for a discontinuity joint set.
#[derive(Debug, Clone, PartialEq)]
pub enum PoleDistribution {
    /// Fisher distribution `p(n̂) ∝ exp(κ μ̂ · n̂)` centered on mean plane orientation (`κ >= 0`).
    Fisher {
        mean_plane: DipOrientation,
        kappa: Qty<FisherKappa>,
    },
    /// Antipodally symmetric Bingham distribution `p(n̂) ∝ exp(-a₁ (v₁·n̂)² - a₂ (v₂·n̂)²)` with
    /// principal modal pole oriented along `mean_plane` (`a₃ = 0`), secondary principal axis
    /// rotated by `minor_axis_roll_deg` in the tangent plane, and concentration penalties
    /// `a1 >= a2 >= 0` (larger `a1, a2` = tighter bipolar cluster; `a1 > 0, a2 = 0` = girdle).
    Bingham {
        mean_plane: DipOrientation,
        minor_axis_roll_deg: Qty<Degrees>,
        concentration_a1: Qty<FisherKappa>,
        concentration_a2: Qty<FisherKappa>,
    },
}

/// Discontinuity joint-set definition for 3D stereographic kinematic analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct JointSetSpec {
    pub set_id: String,
    pub distribution: PoleDistribution,
    /// Discontinuity friction angle `φ_j` in degrees (`0 <= φ_j < 80`).
    pub friction_angle_deg: Qty<Degrees>,
}

/// Bench face geometry and kinematic lateral-limit policy for stereographic MC.
#[derive(Debug, Clone, PartialEq)]
pub struct StereonetKinematicInput {
    pub domain_id: String,
    pub bench_face: DipOrientation,
    /// Lateral strike-alignment limit `Δα_planar` (deg, typically `20°`).
    pub planar_lateral_limit_deg: Qty<Degrees>,
    /// Lateral strike-alignment limit `Δα_topple` (deg, typically `15°–30°`).
    pub toppling_lateral_limit_deg: Qty<Degrees>,
    /// Threshold probability against which `uu_flip_margin` (`INV-015`) is computed (in `(0, 1)`).
    pub decision_threshold_pof: Qty<Probability>,
    /// Declared unknown-unknown (`UU`) epistemic structural allowance in `[0, 1]` (`INV-015`).
    pub declared_uu_allowance: Qty<Probability>,
    pub joint_sets: Vec<JointSetSpec>,
    pub sample_count: usize,
    pub seed_root: u64,
}

/// Per-mode kinematic feasibility summary with explicit `uncalibrated` tagging and `INV-015` UU
/// flip margin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KinematicModeEstimate {
    pub feasible_count: usize,
    pub total_trials: usize,
    pub probability: Qty<Probability>,
    pub mc_standard_error: Qty<Probability>,
    /// Margin `decision_threshold - (probability + declared_uu_allowance)`: negative means
    /// kinematic probability plus UU allowance exceeds the decision threshold (`INV-015`).
    pub uu_flip_margin: Qty<Probability>,
}

/// Complete 3D stereographic kinematic Monte Carlo report (`INV-002` all-false, `uncalibrated`).
#[derive(Debug, Clone, PartialEq)]
pub struct StereonetKinematicReport {
    pub domain_id: String,
    pub sample_count: usize,
    pub seed_root: u64,
    pub planar: KinematicModeEstimate,
    pub wedge: KinematicModeEstimate,
    pub flexural_toppling: KinematicModeEstimate,
    pub any_kinematic_mode: KinematicModeEstimate,
    pub evidence_class: EvidenceClass,
    /// Explicitly `"uncalibrated"` until prospectively scored against field bench mapping (`INV-006`).
    pub calibration_status: &'static str,
    pub declared_uu_allowance: Qty<Probability>,
    /// Permanently `false` (`INV-002`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    /// Permanently `false` (`INV-002`).
    pub execution_authorized: bool,
    pub digest_hex: String,
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(a: [f64; 3]) -> f64 {
    sqrt(dot3(a, a))
}

fn normalize3(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = norm3(a);
    if !n.is_finite() || n <= 1e-12 {
        None
    } else {
        Some([a[0] / n, a[1] / n, a[2] / n])
    }
}

fn wrap_angle_diff_deg(a_deg: f64, b_deg: f64) -> f64 {
    let mut d = (a_deg - b_deg) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d.abs()
}

/// Convert geological `(dip, dip_dir)` to upward-pointing unit pole vector `n̂` (`z >= 0`).
pub fn orientation_to_upward_pole(orient: DipOrientation) -> Result<UnitVec3, Refusal> {
    let dip = orient.dip_deg.value();
    let dir = orient.dip_dir_deg.value();
    if !dip.is_finite() || !dir.is_finite() || !(0.0..=90.0).contains(&dip) {
        return Err(domain_err(
            "stereonet: dip_deg must be finite in [0, 90] and dip_dir_deg must be finite",
        ));
    }
    let deg_to_rad = core::f64::consts::PI / 180.0;
    let (sin_psi, cos_psi) = sin_cos(dip * deg_to_rad);
    let (sin_a, cos_a) = sin_cos(dir * deg_to_rad);
    Ok(UnitVec3::from_raw(
        sin_psi * sin_a,
        sin_psi * cos_a,
        cos_psi,
    ))
}

/// Convert a unit pole vector `n̂` (automatically folded into the upper hemisphere `z >= 0`) back
/// to geological `(dip_deg, dip_dir_deg)`.
pub fn pole_to_orientation(pole: UnitVec3) -> Result<DipOrientation, Refusal> {
    let raw = normalize3(pole.raw())
        .ok_or_else(|| domain_err("stereonet: cannot convert zero vector to orientation"))?;
    let p = if raw[2] < 0.0 {
        [-raw[0], -raw[1], -raw[2]]
    } else {
        raw
    };
    let rad_to_deg = 180.0 / core::f64::consts::PI;
    let horiz = sqrt((p[0] * p[0] + p[1] * p[1]).max(0.0));
    let dip_deg = atan2(horiz, p[2]) * rad_to_deg;
    let mut dip_dir_deg = if horiz <= 1e-12 {
        0.0
    } else {
        atan2(p[0], p[1]) * rad_to_deg
    };
    if dip_dir_deg < 0.0 {
        dip_dir_deg += 360.0;
    }
    Ok(DipOrientation {
        dip_deg: Qty::new(dip_deg),
        dip_dir_deg: Qty::new(dip_dir_deg),
    })
}

/// Deterministic right-handed orthonormal basis `(e1, e2, mu)` on `S²` with `e1 × e2 = mu`.
fn orthonormal_frame(mu: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let ref_vec = if mu[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let e1 = normalize3(cross3(ref_vec, mu)).unwrap_or([1.0, 0.0, 0.0]);
    let e2 = normalize3(cross3(mu, e1)).unwrap_or([0.0, 1.0, 0.0]);
    (e1, e2)
}

/// Draw one unit pole from the Fisher distribution `p(n̂) ∝ exp(κ μ̂ · n̂)` on `S²`.
fn sample_fisher_raw(mu: [f64; 3], kappa: f64, rng: &mut PhiloxStream) -> [f64; 3] {
    let u1 = rng.next_f64_open01();
    let u2 = rng.next_f64_open01();
    let cos_theta = if kappa <= 1e-12 {
        1.0 - 2.0 * u1
    } else {
        // Stable inverse CDF: W = 1 + ln(u1 + (1 - u1) * exp(-2κ)) / κ
        let arg = u1 + (1.0 - u1) * exp(-2.0 * kappa);
        (1.0 + ln(arg.max(1e-300)) / kappa).clamp(-1.0, 1.0)
    };
    let sin_theta = sqrt((1.0 - cos_theta * cos_theta).max(0.0));
    let phi = 2.0 * core::f64::consts::PI * u2;
    let (sin_phi, cos_phi) = sin_cos(phi);
    let (e1, e2) = orthonormal_frame(mu);
    let mut out = [0.0_f64; 3];
    for c in 0..3 {
        out[c] = sin_theta * (cos_phi * e1[c] + sin_phi * e2[c]) + cos_theta * mu[c];
    }
    normalize3(out).unwrap_or(mu)
}

/// Solve the unique scalar `b ∈ (0, 3)` satisfying `Σ_{j=1}^3 1 / (b + 2 a_j) = 1` for
/// `a1 >= a2 >= a3 = 0` (`Kent, Ganeiber & Mardia 2013`).
fn solve_bingham_acg_b(a1: f64, a2: f64) -> f64 {
    if a1 <= 1e-12 && a2 <= 1e-12 {
        return 3.0;
    }
    let f = |b: f64| -> f64 { 1.0 / (b + 2.0 * a1) + 1.0 / (b + 2.0 * a2) + 1.0 / b - 1.0 };
    // f(b) -> +inf as b -> 0+, f(3) <= 0, strictly decreasing on (0, 3].
    let mut lo = 1e-12_f64;
    let mut hi = 3.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if f(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Draw one unit pole from the Bingham distribution `p(n̂) ∝ exp(-a1 (v1·n̂)² - a2 (v2·n̂)²)` on
/// `S²` via exact Kent–Ganeiber–Mardia (2013) Angular Central Gaussian rejection sampling.
fn sample_bingham_raw(
    v1: [f64; 3],
    v2: [f64; 3],
    v3: [f64; 3],
    a1: f64,
    a2: f64,
    b_acg: f64,
    rng: &mut PhiloxStream,
) -> Result<[f64; 3], Refusal> {
    let omega1 = 1.0 + (2.0 * a1) / b_acg;
    let omega2 = 1.0 + (2.0 * a2) / b_acg;
    let sd1 = 1.0 / sqrt(omega1);
    let sd2 = 1.0 / sqrt(omega2);
    let log_const = 0.5 * (3.0 - b_acg) - 1.5 * ln(3.0 / b_acg);

    for _ in 0..MAX_BINGHAM_REJECTION_TRIALS {
        let z1 = rng.next_normal() * sd1;
        let z2 = rng.next_normal() * sd2;
        let z3 = rng.next_normal();
        let norm_sq = z1 * z1 + z2 * z2 + z3 * z3;
        if norm_sq <= 1e-24 {
            continue;
        }
        let inv_n = 1.0 / sqrt(norm_sq);
        let x1 = z1 * inv_n;
        let x2 = z2 * inv_n;
        let x3 = z3 * inv_n;

        let quad_a = a1 * x1 * x1 + a2 * x2 * x2;
        let quad_omega = omega1 * x1 * x1 + omega2 * x2 * x2 + x3 * x3;
        let log_accept = -quad_a + 1.5 * ln(quad_omega) + log_const;
        let u = rng.next_f64_open01();
        if ln(u) <= log_accept {
            let mut out = [0.0_f64; 3];
            for c in 0..3 {
                out[c] = x1 * v1[c] + x2 * v2[c] + x3 * v3[c];
            }
            return Ok(normalize3(out).unwrap_or(v3));
        }
    }
    Err(numeric_err(
        "stereonet: Bingham ACG rejection sampler exceeded trial cap",
    ))
}

/// Exact analytical Fisher cone probability `P(μ̂ · n̂ >= cos θ_0)` on `S²` (closed-form oracle).
pub fn fisher_cone_exact_probability(
    kappa: Qty<FisherKappa>,
    cone_half_angle_deg: Qty<Degrees>,
) -> Result<Qty<Probability>, Refusal> {
    let k = kappa.value();
    let theta_deg = cone_half_angle_deg.value();
    if !k.is_finite() || k < 0.0 || !theta_deg.is_finite() || !(0.0..=180.0).contains(&theta_deg) {
        return Err(domain_err(
            "stereonet: fisher_cone_exact_probability requires kappa >= 0 and cone_half_angle in [0, 180]",
        ));
    }
    let (_, cos_t) = sin_cos(theta_deg * core::f64::consts::PI / 180.0);
    let p = if k <= 1e-12 {
        0.5 * (1.0 - cos_t)
    } else {
        (1.0 - exp(-k * (1.0 - cos_t))) / (1.0 - exp(-2.0 * k))
    };
    Ok(Qty::new(p.clamp(0.0, 1.0)))
}

/// Evaluate planar sliding kinematic feasibility for a single sampled joint plane against the
/// bench face.
pub fn is_planar_kinematically_feasible(
    joint: DipOrientation,
    bench_face: DipOrientation,
    friction_angle_deg: Qty<Degrees>,
    lateral_limit_deg: Qty<Degrees>,
) -> bool {
    let psi_j = joint.dip_deg.value();
    let alpha_j = joint.dip_dir_deg.value();
    let psi_f = bench_face.dip_deg.value();
    let alpha_f = bench_face.dip_dir_deg.value();
    let phi = friction_angle_deg.value();
    let lat = lateral_limit_deg.value();
    psi_j > phi && psi_j < psi_f && wrap_angle_diff_deg(alpha_j, alpha_f) <= lat
}

/// Evaluate exact 3D vector-geometry Markland wedge kinematic feasibility for two sampled joint
/// poles `(n̂₁, n̂₂)` against the bench face upward normal `n̂_f`.
pub fn is_wedge_kinematically_feasible(
    pole1: UnitVec3,
    pole2: UnitVec3,
    bench_face: DipOrientation,
    friction_angle_deg: Qty<Degrees>,
) -> Result<bool, Refusal> {
    let face_n = orientation_to_upward_pole(bench_face)?.raw();
    Ok(wedge_feasible_raw(
        pole1.raw(),
        pole2.raw(),
        face_n,
        friction_angle_deg.value(),
    ))
}

fn wedge_feasible_raw(p1: [f64; 3], p2: [f64; 3], face_n: [f64; 3], phi_deg: f64) -> bool {
    let cross = cross3(p1, p2);
    let Some(mut inter) = normalize3(cross) else {
        return false;
    };
    // Orient line of intersection downward (z <= 0).
    if inter[2] > 0.0 {
        inter = [-inter[0], -inter[1], -inter[2]];
    }
    // Must daylight on the bench face (downward intersection points into free air side of face).
    if dot3(inter, face_n) <= 1e-12 {
        return false;
    }
    let horiz = sqrt((inter[0] * inter[0] + inter[1] * inter[1]).max(0.0));
    let plunge_deg = atan2(-inter[2], horiz) * (180.0 / core::f64::consts::PI);
    plunge_deg > phi_deg
}

/// Evaluate Goodman & Bray (1976) flexural toppling kinematic feasibility for a single joint
/// dipping into the bench face.
pub fn is_flexural_toppling_feasible(
    joint: DipOrientation,
    bench_face: DipOrientation,
    friction_angle_deg: Qty<Degrees>,
    lateral_limit_deg: Qty<Degrees>,
) -> bool {
    let psi_j = joint.dip_deg.value();
    let alpha_j = joint.dip_dir_deg.value();
    let psi_f = bench_face.dip_deg.value();
    let alpha_f = bench_face.dip_dir_deg.value();
    let phi = friction_angle_deg.value();
    let lat = lateral_limit_deg.value();
    // Plane dips into the slope (~opposite bench face dip direction) and steep enough for
    // interlayer slip: (90° - ψ_j) + φ <= ψ_f  <=>  ψ_j >= 90° - ψ_f + φ (excluding horizontal ψ_j == 0).
    let opp_dir = (alpha_j + 180.0) % 360.0;
    psi_j > 0.0 && wrap_angle_diff_deg(opp_dir, alpha_f) <= lat && psi_j >= (90.0 - psi_f + phi)
}

enum PreparedSampler {
    Fisher {
        mu: [f64; 3],
        kappa: f64,
    },
    Bingham {
        v1: [f64; 3],
        v2: [f64; 3],
        v3: [f64; 3],
        a1: f64,
        a2: f64,
        b_acg: f64,
    },
}

impl PreparedSampler {
    fn from_dist(dist: &PoleDistribution) -> Result<Self, Refusal> {
        match dist {
            PoleDistribution::Fisher { mean_plane, kappa } => {
                let k = kappa.value();
                if !k.is_finite() || k < 0.0 {
                    return Err(domain_err(
                        "stereonet: Fisher kappa must be finite and >= 0",
                    ));
                }
                let mu = orientation_to_upward_pole(*mean_plane)?.raw();
                Ok(Self::Fisher { mu, kappa: k })
            }
            PoleDistribution::Bingham {
                mean_plane,
                minor_axis_roll_deg,
                concentration_a1,
                concentration_a2,
            } => {
                let roll = minor_axis_roll_deg.value();
                let a1 = concentration_a1.value();
                let a2 = concentration_a2.value();
                if !roll.is_finite() || !a1.is_finite() || !a2.is_finite() || a2 < 0.0 || a1 < a2 {
                    return Err(domain_err(
                        "stereonet: Bingham requires finite roll and concentration_a1 >= concentration_a2 >= 0",
                    ));
                }
                let v3 = orientation_to_upward_pole(*mean_plane)?.raw();
                let (e1, e2) = orthonormal_frame(v3);
                let (sr, cr) = sin_cos(roll * core::f64::consts::PI / 180.0);
                let mut v1 = [0.0_f64; 3];
                let mut v2 = [0.0_f64; 3];
                for c in 0..3 {
                    v1[c] = cr * e1[c] + sr * e2[c];
                    v2[c] = -sr * e1[c] + cr * e2[c];
                }
                let b_acg = solve_bingham_acg_b(a1, a2);
                Ok(Self::Bingham {
                    v1,
                    v2,
                    v3,
                    a1,
                    a2,
                    b_acg,
                })
            }
        }
    }

    fn draw_upward(&self, rng: &mut PhiloxStream) -> Result<[f64; 3], Refusal> {
        let mut p = match *self {
            Self::Fisher { mu, kappa } => sample_fisher_raw(mu, kappa, rng),
            Self::Bingham {
                v1,
                v2,
                v3,
                a1,
                a2,
                b_acg,
            } => sample_bingham_raw(v1, v2, v3, a1, a2, b_acg, rng)?,
        };
        if p[2] < 0.0 {
            p = [-p[0], -p[1], -p[2]];
        }
        Ok(p)
    }
}

fn build_mode_estimate(
    feasible_count: usize,
    total_trials: usize,
    threshold: f64,
    uu_allowance: f64,
) -> KinematicModeEstimate {
    let p = if total_trials == 0 {
        0.0
    } else {
        feasible_count as f64 / total_trials as f64
    };
    let se = if total_trials == 0 {
        0.0
    } else {
        sqrt((p * (1.0 - p)).max(0.0) / total_trials as f64)
    };
    let margin = threshold - (p + uu_allowance);
    KinematicModeEstimate {
        feasible_count,
        total_trials,
        probability: Qty::new(p),
        mc_standard_error: Qty::new(se),
        uu_flip_margin: Qty::new(margin),
    }
}

/// Run deterministic 3D `S²` Fisher/Bingham stereographic kinematic Monte Carlo (`NB-23.1`).
pub fn run_stereonet_kinematic_mc(
    input: &StereonetKinematicInput,
) -> Result<StereonetKinematicReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("stereonet: domain_id must be non-empty"));
    }
    if input.sample_count == 0 || input.sample_count > MAX_STEREONET_SAMPLES {
        return Err(domain_err(format!(
            "stereonet: sample_count {} must lie in 1..={MAX_STEREONET_SAMPLES}",
            input.sample_count
        )));
    }
    let face_n = orientation_to_upward_pole(input.bench_face)?.raw();
    let lat_p = input.planar_lateral_limit_deg.value();
    let lat_t = input.toppling_lateral_limit_deg.value();
    let thresh = input.decision_threshold_pof.value();
    let uu = input.declared_uu_allowance.value();
    if !lat_p.is_finite()
        || !(0.0..=90.0).contains(&lat_p)
        || !lat_t.is_finite()
        || !(0.0..=90.0).contains(&lat_t)
    {
        return Err(domain_err(
            "stereonet: lateral limits must be finite and in [0, 90] degrees",
        ));
    }
    if !thresh.is_finite()
        || !(0.0..=1.0).contains(&thresh)
        || !uu.is_finite()
        || !(0.0..=1.0).contains(&uu)
    {
        return Err(domain_err(
            "stereonet: decision_threshold_pof and declared_uu_allowance must lie in [0, 1]",
        ));
    }
    if input.joint_sets.is_empty() {
        return Err(domain_err(
            "stereonet: at least one joint set is required for kinematic MC",
        ));
    }

    let mut samplers = Vec::with_capacity(input.joint_sets.len());
    let mut frictions = Vec::with_capacity(input.joint_sets.len());
    for js in &input.joint_sets {
        if js.set_id.trim().is_empty() {
            return Err(domain_err("stereonet: joint set_id must be non-empty"));
        }
        let phi = js.friction_angle_deg.value();
        if !phi.is_finite() || !(0.0..80.0).contains(&phi) {
            return Err(domain_err(format!(
                "stereonet: joint set '{}' friction_angle_deg must lie in [0, 80)",
                js.set_id
            )));
        }
        samplers.push(PreparedSampler::from_dist(&js.distribution)?);
        frictions.push(phi);
    }

    let mut rngs: Vec<PhiloxStream> = (0..samplers.len())
        .map(|idx| {
            PhiloxStream::new(RngKey {
                seed_root: input.seed_root,
                partition: 0x5354_4552, // "STER"
                domain: idx as u32,
                var_group: 1,
                realization: 0,
                brick: 0,
            })
        })
        .collect();

    let mut planar_hits = 0usize;
    let mut wedge_hits = 0usize;
    let mut toppling_hits = 0usize;
    let mut any_hits = 0usize;

    let m = samplers.len();
    let mut poles = vec![[0.0_f64; 3]; m];
    let mut orients = Vec::with_capacity(m);

    for _ in 0..input.sample_count {
        orients.clear();
        let mut p_hit = false;
        let mut t_hit = false;
        for j in 0..m {
            let p = samplers[j].draw_upward(&mut rngs[j])?;
            poles[j] = p;
            let orient = pole_to_orientation(UnitVec3::from_raw(p[0], p[1], p[2]))?;
            if is_planar_kinematically_feasible(
                orient,
                input.bench_face,
                Qty::new(frictions[j]),
                input.planar_lateral_limit_deg,
            ) {
                p_hit = true;
            }
            if is_flexural_toppling_feasible(
                orient,
                input.bench_face,
                Qty::new(frictions[j]),
                input.toppling_lateral_limit_deg,
            ) {
                t_hit = true;
            }
            orients.push(orient);
        }

        let mut w_hit = false;
        'wedge_pairs: for a in 0..m {
            for b in (a + 1)..m {
                // Conservative joint-pair effective friction: minimum friction of the two planes.
                let phi_pair = frictions[a].min(frictions[b]);
                if wedge_feasible_raw(poles[a], poles[b], face_n, phi_pair) {
                    w_hit = true;
                    break 'wedge_pairs;
                }
            }
        }

        if p_hit {
            planar_hits += 1;
        }
        if w_hit {
            wedge_hits += 1;
        }
        if t_hit {
            toppling_hits += 1;
        }
        if p_hit || w_hit || t_hit {
            any_hits += 1;
        }
    }

    let planar = build_mode_estimate(planar_hits, input.sample_count, thresh, uu);
    let wedge = build_mode_estimate(wedge_hits, input.sample_count, thresh, uu);
    let flexural_toppling = build_mode_estimate(toppling_hits, input.sample_count, thresh, uu);
    let any_kinematic_mode = build_mode_estimate(any_hits, input.sample_count, thresh, uu);

    #[inline]
    fn canon_bits(v: f64) -> u64 {
        if v == 0.0 {
            0.0_f64.to_bits()
        } else {
            v.to_bits()
        }
    }

    let mut enc = Encoder::new_frame(*b"HSTR", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(input.sample_count as u64);
    enc.put_u64(input.seed_root);
    enc.put_u64(canon_bits(planar.probability.value()));
    enc.put_u64(canon_bits(wedge.probability.value()));
    enc.put_u64(canon_bits(flexural_toppling.probability.value()));
    enc.put_u64(canon_bits(any_kinematic_mode.probability.value()));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StereonetKinematicReport {
        domain_id: input.domain_id.clone(),
        sample_count: input.sample_count,
        seed_root: input.seed_root,
        planar,
        wedge,
        flexural_toppling,
        any_kinematic_mode,
        evidence_class: EvidenceClass::ModelledUncalibrated,
        calibration_status: "uncalibrated",
        declared_uu_allowance: input.declared_uu_allowance,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fisher_sampler_recovers_exact_analytic_cone_probability() {
        let mean_orient = DipOrientation {
            dip_deg: Qty::new(0.0),
            dip_dir_deg: Qty::new(0.0),
        };
        let mu = orientation_to_upward_pole(mean_orient)
            .expect("vertical pole")
            .raw();
        let kappa = 12.0;
        let cone_deg = 22.0;
        let expected = fisher_cone_exact_probability(Qty::new(kappa), Qty::new(cone_deg))
            .expect("analytic Fisher prob")
            .value();
        let (_, cos_cone) = sin_cos(cone_deg * core::f64::consts::PI / 180.0);

        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 0xF154_E201,
            partition: 1,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        let n = 40_000usize;
        let mut inside = 0usize;
        for _ in 0..n {
            let p = sample_fisher_raw(mu, kappa, &mut rng);
            if dot3(p, mu) >= cos_cone {
                inside += 1;
            }
        }
        let emp = inside as f64 / n as f64;
        let se = sqrt(expected * (1.0 - expected) / n as f64);
        assert!(
            (emp - expected).abs() <= 3.5 * se,
            "Fisher cone empirical={emp:.5} vs exact={expected:.5} (3.5*se={:.5})",
            3.5 * se
        );
    }

    #[test]
    fn bingham_bipolar_and_girdle_concentrations_and_kinematic_modes() {
        // Two orthogonal joint sets intersecting into a bench face dipping 70° toward 090° (East):
        // J1 dips 55° toward 045° (NE), J2 dips 55° toward 135° (SE) -> intersection plunges East
        // at ~45.3° (daylights on 70° East face and exceeds 28° friction => ~100% wedge!).
        // J3 dips 80° toward 270° (West, into the slope) => toppling criterion: 80 >= 90 - 70 + 28 = 48 => ~100% toppling!
        let input = StereonetKinematicInput {
            domain_id: "BENCH-EAST-WALL".to_string(),
            bench_face: DipOrientation {
                dip_deg: Qty::new(70.0),
                dip_dir_deg: Qty::new(90.0),
            },
            planar_lateral_limit_deg: Qty::new(20.0),
            toppling_lateral_limit_deg: Qty::new(20.0),
            decision_threshold_pof: Qty::new(0.15),
            declared_uu_allowance: Qty::new(0.05),
            joint_sets: vec![
                JointSetSpec {
                    set_id: "J1-NE".to_string(),
                    distribution: PoleDistribution::Fisher {
                        mean_plane: DipOrientation {
                            dip_deg: Qty::new(55.0),
                            dip_dir_deg: Qty::new(45.0),
                        },
                        kappa: Qty::new(80.0),
                    },
                    friction_angle_deg: Qty::new(28.0),
                },
                JointSetSpec {
                    set_id: "J2-SE".to_string(),
                    distribution: PoleDistribution::Bingham {
                        mean_plane: DipOrientation {
                            dip_deg: Qty::new(55.0),
                            dip_dir_deg: Qty::new(135.0),
                        },
                        minor_axis_roll_deg: Qty::new(15.0),
                        concentration_a1: Qty::new(60.0),
                        concentration_a2: Qty::new(40.0),
                    },
                    friction_angle_deg: Qty::new(28.0),
                },
                JointSetSpec {
                    set_id: "J3-TOPPLE".to_string(),
                    distribution: PoleDistribution::Fisher {
                        mean_plane: DipOrientation {
                            dip_deg: Qty::new(80.0),
                            dip_dir_deg: Qty::new(270.0),
                        },
                        kappa: Qty::new(90.0),
                    },
                    friction_angle_deg: Qty::new(28.0),
                },
            ],
            sample_count: 2_000,
            seed_root: 0xB146_0001,
        };
        let r1 = run_stereonet_kinematic_mc(&input).expect("stereonet run 1");
        let r2 = run_stereonet_kinematic_mc(&input).expect("stereonet run 2");
        assert_eq!(r1.digest_hex, r2.digest_hex, "BitwisePortable replay");
        assert!(r1.wedge.probability.value() > 0.95);
        assert!(r1.flexural_toppling.probability.value() > 0.95);
        assert!(r1.planar.probability.value() < 0.05);
        assert_eq!(r1.calibration_status, "uncalibrated");
        assert_eq!(r1.evidence_class, EvidenceClass::ModelledUncalibrated);
        assert!(!r1.geotechnical_signoff);
        assert!(!r1.regulatory_compliance_claim);
        assert!(!r1.execution_authorized);
        // UU flip margin is negative because wedge PoF + 0.05 >> 0.15 threshold.
        assert!(r1.wedge.uu_flip_margin.value() < 0.0);
    }

    #[test]
    fn stereonet_refuses_invalid_bingham_and_dip_domains() {
        let bad = StereonetKinematicInput {
            domain_id: "BAD".to_string(),
            bench_face: DipOrientation {
                dip_deg: Qty::new(70.0),
                dip_dir_deg: Qty::new(90.0),
            },
            planar_lateral_limit_deg: Qty::new(20.0),
            toppling_lateral_limit_deg: Qty::new(20.0),
            decision_threshold_pof: Qty::new(0.10),
            declared_uu_allowance: Qty::new(0.02),
            joint_sets: vec![JointSetSpec {
                set_id: "J-BAD".to_string(),
                distribution: PoleDistribution::Bingham {
                    mean_plane: DipOrientation {
                        dip_deg: Qty::new(50.0),
                        dip_dir_deg: Qty::new(90.0),
                    },
                    minor_axis_roll_deg: Qty::new(0.0),
                    concentration_a1: Qty::new(5.0),
                    concentration_a2: Qty::new(10.0), // invalid: a1 < a2
                },
                friction_angle_deg: Qty::new(25.0),
            }],
            sample_count: 100,
            seed_root: 1,
        };
        let err = run_stereonet_kinematic_mc(&bad).expect_err("a1 < a2 must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Horizontal bed (dip == 0°) cannot topple even on a vertical frictionless bench face.
        let horiz = DipOrientation {
            dip_deg: Qty::new(0.0),
            dip_dir_deg: Qty::new(270.0),
        };
        let vert_face = DipOrientation {
            dip_deg: Qty::new(90.0),
            dip_dir_deg: Qty::new(90.0),
        };
        assert!(!is_flexural_toppling_feasible(
            horiz,
            vert_face,
            Qty::new(0.0),
            Qty::new(30.0)
        ));
    }
}
