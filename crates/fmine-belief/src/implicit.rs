//! Determinism: BitwisePortable
//! Local polyharmonic-cubic (`phi(r) = r^3`) Radial Basis Function (RBF) implicit geological
//! contact interpolator with affine polynomial drift `c0 + c1*x + c2*y + c3*z`, soft-contact
//! domain blending weights, and hard/smooth CSG design envelopes (plan §13.3, §13.9).
//!
//! Note (§13.9): Hard/smooth CSG is for **design envelopes** (pit/stope solids, exclusion zones);
//! geological chronology (fault offsets, erode/onlap) is modelled via ordered domain fields.

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, MassFraction, Neutral, Qty};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Control point `(x, y, z)` with signed distance `signed_value` (`0` on contact, `>0` inside).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RbfControlPoint {
    pub x_m: Qty<Length>,
    pub y_m: Qty<Length>,
    pub z_m: Qty<Length>,
    pub signed_value: Qty<Length>,
}

/// Input control set for fitting a local polyharmonic-cubic RBF implicit field.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitRbfInput {
    pub surface_id: String,
    pub control_points: Vec<RbfControlPoint>,
    /// Non-negative nugget/smoothing regularization (`0.0` = exact interpolation).
    pub smoothing_lambda: Qty<Neutral>,
}

/// Fitted polyharmonic-cubic RBF model: `f(p) = sum_i w_i ||p - x_i||^3 + c0 + c1*x + c2*y + c3*z`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitRbfModel {
    pub surface_id: String,
    pub control_points: Vec<RbfControlPoint>,
    pub rbf_weights: Vec<Qty<Neutral>>,
    pub poly_coeffs: [Qty<Neutral>; 4],
    pub max_control_residual: Qty<Length>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Deterministic dense linear solve `A x = b` via Gaussian elimination with scaled partial pivoting.
fn solve_dense_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Result<Vec<f64>, Refusal> {
    let n = b.len();
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > pivot_abs {
                pivot_abs = v;
                pivot_row = r;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= 1e-12 {
            return Err(domain_err(
                "fmine-belief::implicit: singular RBF collocation matrix (points coplanar or duplicated)",
            ));
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let piv = a[col][col];
        for r in (col + 1)..n {
            let factor = a[r][col] / piv;
            a[r][col] = 0.0;
            for c in (col + 1)..n {
                a[r][c] -= factor * a[col][c];
            }
            b[r] -= factor * b[col];
        }
    }

    let mut x = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        let val = sum / a[i][i];
        if !val.is_finite() {
            return Err(domain_err(
                "fmine-belief::implicit: non-finite solution during back-substitution",
            ));
        }
        x[i] = val;
    }
    Ok(x)
}

fn eval_raw(
    pts: &[RbfControlPoint],
    weights: &[f64],
    poly: [f64; 4],
    x: f64,
    y: f64,
    z: f64,
) -> f64 {
    let mut sum = poly[0] + poly[1] * x + poly[2] * y + poly[3] * z;
    for (pt, &w) in pts.iter().zip(weights.iter()) {
        let dx = x - pt.x_m.value();
        let dy = y - pt.y_m.value();
        let dz = z - pt.z_m.value();
        let r2 = dx * dx + dy * dy + dz * dz;
        let r = sqrt(r2);
        sum += w * (r2 * r);
    }
    sum
}

/// Fit an exact (or regularized) polyharmonic-cubic RBF with linear drift (`fmine-belief::implicit`).
pub fn fit_implicit_rbf(input: &ImplicitRbfInput) -> Result<ImplicitRbfModel, Refusal> {
    if input.surface_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-belief::implicit: surface_id must be non-empty",
        ));
    }
    let m = input.control_points.len();
    if !(4..=512).contains(&m) {
        return Err(domain_err(
            "fmine-belief::implicit: local RBF requires 4..=512 non-coplanar control points",
        ));
    }
    let lam = input.smoothing_lambda.value();
    if !lam.is_finite() || lam < 0.0 {
        return Err(domain_err(
            "fmine-belief::implicit: smoothing_lambda must be finite and non-negative",
        ));
    }
    for pt in &input.control_points {
        if !pt.x_m.value().is_finite()
            || !pt.y_m.value().is_finite()
            || !pt.z_m.value().is_finite()
            || !pt.signed_value.value().is_finite()
        {
            return Err(domain_err(
                "fmine-belief::implicit: control point coordinates and values must be finite",
            ));
        }
    }

    let dim = m + 4;
    let mut mat = vec![vec![0.0_f64; dim]; dim];
    let mut rhs = vec![0.0_f64; dim];

    for i in 0..m {
        let pi = input.control_points[i];
        let (pix, piy, piz) = (pi.x_m.value(), pi.y_m.value(), pi.z_m.value());
        rhs[i] = pi.signed_value.value();
        for j in 0..m {
            if i == j {
                mat[i][j] = lam;
            } else {
                let pj = input.control_points[j];
                let dx = pix - pj.x_m.value();
                let dy = piy - pj.y_m.value();
                let dz = piz - pj.z_m.value();
                let r2 = dx * dx + dy * dy + dz * dz;
                mat[i][j] = r2 * sqrt(r2);
            }
        }
        // Linear polynomial block P = [1, x, y, z]
        mat[i][m] = 1.0;
        mat[i][m + 1] = pix;
        mat[i][m + 2] = piy;
        mat[i][m + 3] = piz;
        mat[m][i] = 1.0;
        mat[m + 1][i] = pix;
        mat[m + 2][i] = piy;
        mat[m + 3][i] = piz;
    }

    let sol = solve_dense_linear(mat, rhs)?;
    let rbf_weights = sol[..m].to_vec();
    let poly_coeffs = [sol[m], sol[m + 1], sol[m + 2], sol[m + 3]];

    let mut max_res = 0.0_f64;
    for pt in &input.control_points {
        let pred = eval_raw(
            &input.control_points,
            &rbf_weights,
            poly_coeffs,
            pt.x_m.value(),
            pt.y_m.value(),
            pt.z_m.value(),
        );
        let err = (pred - pt.signed_value.value()).abs();
        if err > max_res {
            max_res = err;
        }
    }

    let norm = |x: f64| if x == 0.0 { 0.0 } else { x };
    let mut enc = Encoder::new_frame(*b"IRBF", 1);
    enc.put_str(&input.surface_id);
    enc.put_u64(m as u64);
    for &w in &rbf_weights {
        enc.put_u64(norm(w).to_bits());
    }
    for &c in &poly_coeffs {
        enc.put_u64(norm(c).to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ImplicitRbfModel {
        surface_id: input.surface_id.clone(),
        control_points: input.control_points.clone(),
        rbf_weights: rbf_weights.into_iter().map(Qty::new).collect(),
        poly_coeffs: poly_coeffs.map(Qty::new),
        max_control_residual: Qty::new(max_res),
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Query request to evaluate an [`ImplicitRbfModel`] and soft-contact blending weight.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitQueryPoint {
    pub x_m: Qty<Length>,
    pub y_m: Qty<Length>,
    pub z_m: Qty<Length>,
    /// Soft-contact transition bandwidth `h > 0` (metres) for sigmoid blend `1 / (1 + exp(-f/h))`.
    pub soft_contact_bandwidth_m: Qty<Length>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitEvalReport {
    pub signed_distance_m: Qty<Length>,
    pub inside_domain: bool,
    /// Smooth soft-contact weight in `(0, 1)` feeding domain-free CRN blending (`BD-317`).
    pub soft_blend_weight: MassFraction,
}

/// Evaluate signed distance and soft-contact domain blend weight at a query point.
pub fn evaluate_implicit_rbf(
    model: &ImplicitRbfModel,
    query: &ImplicitQueryPoint,
) -> Result<ImplicitEvalReport, Refusal> {
    let (qx, qy, qz, bw) = (
        query.x_m.value(),
        query.y_m.value(),
        query.z_m.value(),
        query.soft_contact_bandwidth_m.value(),
    );
    if !qx.is_finite() || !qy.is_finite() || !qz.is_finite() || !bw.is_finite() || bw <= 0.0 {
        return Err(domain_err(
            "fmine-belief::implicit: query coordinates must be finite and bandwidth > 0",
        ));
    }
    let raw_weights: Vec<f64> = model.rbf_weights.iter().map(|w| w.value()).collect();
    let raw_poly = model.poly_coeffs.map(Qty::value);
    let f = eval_raw(&model.control_points, &raw_weights, raw_poly, qx, qy, qz);
    let scaled = (f / bw).clamp(-40.0, 40.0);
    let soft_blend_weight = MassFraction::new(1.0 / (1.0 + exp(-scaled)))
        .map_err(|_| domain_err("fmine-belief::implicit: soft_blend_weight out of [0, 1]"))?;
    Ok(ImplicitEvalReport {
        signed_distance_m: Qty::new(f),
        inside_domain: f >= 0.0,
        soft_blend_weight,
    })
}

/// CSG operation for engineering **design envelopes** (pit/stope solids, §13.9; never geology).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsgOp {
    HardUnion,
    HardIntersection,
    HardDifference,
    SmoothUnion,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CsgEnvelopeInput {
    pub op: CsgOp,
    /// Signed distance to envelope A (`<= 0` inside convention for SDFs).
    pub sdf_a_m: Qty<Length>,
    /// Signed distance to envelope B (`<= 0` inside convention for SDFs).
    pub sdf_b_m: Qty<Length>,
    /// Polynomial smooth-min radius `k > 0` (used for `SmoothUnion`).
    pub smooth_radius_m: Qty<Length>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CsgEnvelopeReport {
    pub combined_sdf_m: Qty<Length>,
    pub inside_envelope: bool,
}

/// Combine two design-envelope signed-distance values via hard or polynomial smooth CSG (§13.9).
pub fn evaluate_csg_envelope(input: &CsgEnvelopeInput) -> Result<CsgEnvelopeReport, Refusal> {
    let a = input.sdf_a_m.value();
    let b = input.sdf_b_m.value();
    if !a.is_finite() || !b.is_finite() {
        return Err(domain_err(
            "fmine-belief::implicit: SDF values must be finite",
        ));
    }
    let combined_sdf_m = match input.op {
        CsgOp::HardUnion => a.min(b),
        CsgOp::HardIntersection => a.max(b),
        CsgOp::HardDifference => a.max(-b),
        CsgOp::SmoothUnion => {
            let k = input.smooth_radius_m.value();
            if !k.is_finite() || k <= 0.0 {
                return Err(domain_err(
                    "fmine-belief::implicit: smooth_radius_m must be > 0 for SmoothUnion",
                ));
            }
            let h = (k - (a - b).abs()).max(0.0) / k;
            a.min(b) - 0.25 * h * h * k
        }
    };
    Ok(CsgEnvelopeReport {
        combined_sdf_m: Qty::new(combined_sdf_m),
        inside_envelope: combined_sdf_m <= 0.0,
    })
}
