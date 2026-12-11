//! Determinism: BitwisePortable
//! Strictly convex Atkinson co-content underground ventilation network solver (`NB-23.2` / `bd-s7mp.2`,
//! plan §16.6).
//!
//! # Mathematical Formulation
//! On a connected directed airway graph `G = (V, E)` with Atkinson resistances `R_e = R_airway,e + R_reg,e > 0`,
//! natural ventilation pressures `P_nvp,e`, and monotonically non-increasing (passive) fan curves
//! `P_fan,e(Q)` (`P'_fan,e(Q) <= 0`), steady-state equilibrium minimizes the strictly convex
//! co-content energy functional:
//!
//!   `Φ(Q) = Σ_{e ∈ E} [ (1/3) R_e |Q_e|³ − P_nvp,e Q_e − ∫₀^{Q_e} P_fan,e(q) dq ]`
//!
//! over the affine Kirchhoff mass-conservation subspace `Q(x) = Q_0 + Cᵀ x` parameterized by the
//! fundamental cycle basis `C ∈ {-1, 0, +1}^{c × m}` of a deterministic spanning tree `T`.
//!
//! - Exact Kirchhoff node conservation `A Q = b` holds at every iteration (`INV-005`; disconnected
//!   graphs or unbalanced external node flows refuse with `FMINE-REF-101`).
//! - Non-monotonic / fan-stall curves (`P'_fan(Q) > 0`) violate convexity and refuse immediately
//!   with `FMINE-REF-207` (never silently clamped or oscillated).
//! - Exact airway-resistance sensitivity Jacobian `∂Q / ∂R_e` is solved via the Implicit Function
//!   Theorem from the converged Cholesky factor of the cycle Hessian `H(x*) = C diag(d) Cᵀ`.
//! - Strictly read-only analysis (`INV-011`, `INV-002`: `execution_authorized = false`,
//!   `geotechnical_signoff = false`, `regulatory_compliance_claim = false`).

use std::collections::{BTreeMap, VecDeque};

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

use crate::{
    AirflowM3PerSec, AtkinsonResistance, CoContentWatts, FanLinearSlope, FanQuadraticCoeff,
    FlowResistanceSens, Kilowatts, PressurePa,
};

/// Maximum junctions (nodes) in one underground ventilation network solve.
pub const MAX_VENT_NODES: usize = 256;

/// Maximum airways (branches) in one underground ventilation network solve.
pub const MAX_VENT_BRANCHES: usize = 512;

/// Maximum damped Newton iterations on the strictly convex co-content objective.
pub const MAX_VENT_ITERATIONS: usize = 120;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn conservation_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::Conservation101, msg.into())
}

fn numeric_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, msg.into())
}

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// One `(Q, P)` knot on a piecewise-linear fan pressure-volume curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FanCurvePoint {
    pub flow_m3_per_s: Qty<AirflowM3PerSec>,
    pub pressure_pa: Qty<PressurePa>,
}

/// Monotonically non-increasing fan pressure-volume characteristic `P_fan(Q)`.
#[derive(Debug, Clone, PartialEq)]
pub enum FanCurve {
    /// Quadratic curve `P_fan(Q) = p0 + p1 * Q + p2 * Q²` with `p1 <= 0` and `p2 <= 0` on `Q >= 0`
    /// (extended symmetrically with non-increasing slope `p1` for `Q < 0` to preserve strict convexity).
    Quadratic {
        p0_pa: Qty<PressurePa>,
        p1_pa_per_m3s: Qty<FanLinearSlope>,
        p2_pa_per_m3s2: Qty<FanQuadraticCoeff>,
    },
    /// Piecewise-linear curve through strictly increasing flow knots with non-increasing pressure
    /// (`P_{k+1} <= P_k`). Any positive-slope stall segment refuses with `FMINE-REF-207`.
    PiecewiseLinear { points: Vec<FanCurvePoint> },
}

impl FanCurve {
    fn validate(&self, branch_id: &str) -> Result<(), Refusal> {
        match self {
            Self::Quadratic {
                p0_pa,
                p1_pa_per_m3s,
                p2_pa_per_m3s2,
            } => {
                let (p0, p1, p2) = (p0_pa.value(), p1_pa_per_m3s.value(), p2_pa_per_m3s2.value());
                if !p0.is_finite() || !p1.is_finite() || !p2.is_finite() {
                    return Err(domain_err(format!(
                        "ventilation: branch '{branch_id}' fan curve coefficients must be finite"
                    )));
                }
                if p1 > 1e-12 || p2 > 1e-12 {
                    return Err(numeric_err(format!(
                        "ventilation: branch '{branch_id}' quadratic fan curve has positive slope/curvature \
                         (p1={p1:.4}, p2={p2:.4}) indicating non-passive fan-stall instability"
                    )));
                }
                Ok(())
            }
            Self::PiecewiseLinear { points } => {
                if points.len() < 2 {
                    return Err(domain_err(format!(
                        "ventilation: branch '{branch_id}' piecewise fan curve requires >= 2 points"
                    )));
                }
                for (idx, pt) in points.iter().enumerate() {
                    if !pt.flow_m3_per_s.value().is_finite() || !pt.pressure_pa.value().is_finite()
                    {
                        return Err(domain_err(format!(
                            "ventilation: branch '{branch_id}' fan point {idx} must be finite"
                        )));
                    }
                    if idx > 0 {
                        let prev = points[idx - 1];
                        let dq = pt.flow_m3_per_s.value() - prev.flow_m3_per_s.value();
                        let dp = pt.pressure_pa.value() - prev.pressure_pa.value();
                        if dq <= 1e-12 {
                            return Err(domain_err(format!(
                                "ventilation: branch '{branch_id}' fan curve flows must strictly increase at point {idx}"
                            )));
                        }
                        if dp > 1e-12 {
                            return Err(numeric_err(format!(
                                "ventilation: branch '{branch_id}' fan curve rises from {:.2} Pa to {:.2} Pa \
                                 (positive slope = fan-stall instability; violates strict co-content convexity)",
                                prev.pressure_pa.value(),
                                pt.pressure_pa.value()
                            )));
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Evaluate `(P_fan(q), dP_fan/dq, integral_0^q P_fan(s) ds)` preserving exact concavity of the
    /// integral (hence convexity of `-integral`).
    fn eval(&self, q: f64) -> (f64, f64, f64) {
        match self {
            Self::Quadratic {
                p0_pa,
                p1_pa_per_m3s,
                p2_pa_per_m3s2,
            } => {
                let p0 = p0_pa.value();
                let p1 = p1_pa_per_m3s.value();
                let p2 = p2_pa_per_m3s2.value();
                if q >= 0.0 {
                    let p = p0 + p1 * q + p2 * q * q;
                    let dp = p1 + 2.0 * p2 * q;
                    let int_p = p0 * q + 0.5 * p1 * q * q + (p2 / 3.0) * q * q * q;
                    (p, dp, int_p)
                } else {
                    // For reverse flow q < 0, keep C^1 linear extension with slope p1 <= 0 so
                    // P'_fan(q) <= 0 everywhere on R (global convexity without artificial stall).
                    let p = p0 + p1 * q;
                    let dp = p1;
                    let int_p = p0 * q + 0.5 * p1 * q * q;
                    (p, dp, int_p)
                }
            }
            Self::PiecewiseLinear { points } => {
                let first = points[0];
                let last = points[points.len() - 1];
                let q0 = first.flow_m3_per_s.value();
                let p0 = first.pressure_pa.value();
                let s_first =
                    (points[1].pressure_pa.value() - p0) / (points[1].flow_m3_per_s.value() - q0);
                let s_last = (last.pressure_pa.value()
                    - points[points.len() - 2].pressure_pa.value())
                    / (last.flow_m3_per_s.value() - points[points.len() - 2].flow_m3_per_s.value());

                let eval_antideriv = |x: f64| -> (f64, f64, f64) {
                    if x <= q0 {
                        let dx = x - q0;
                        let p = p0 + s_first * dx;
                        // Integral from q0 to x:
                        let int_from_q0 = p0 * dx + 0.5 * s_first * dx * dx;
                        return (p, s_first, int_from_q0);
                    }
                    let mut acc = 0.0_f64;
                    for seg in points.windows(2) {
                        let qa = seg[0].flow_m3_per_s.value();
                        let pa = seg[0].pressure_pa.value();
                        let qb = seg[1].flow_m3_per_s.value();
                        let pb = seg[1].pressure_pa.value();
                        let slope = (pb - pa) / (qb - qa);
                        if x <= qb {
                            let dx = x - qa;
                            let p = pa + slope * dx;
                            let int_seg = pa * dx + 0.5 * slope * dx * dx;
                            return (p, slope, acc + int_seg);
                        }
                        acc += 0.5 * (pa + pb) * (qb - qa);
                    }
                    let ql = last.flow_m3_per_s.value();
                    let pl = last.pressure_pa.value();
                    let dx = x - ql;
                    let p = pl + s_last * dx;
                    let int_tail = pl * dx + 0.5 * s_last * dx * dx;
                    (p, s_last, acc + int_tail)
                };

                let (p_q, dp_q, a_q) = eval_antideriv(q);
                let (_, _, a_0) = eval_antideriv(0.0);
                (p_q, dp_q, a_q - a_0)
            }
        }
    }
}

/// Directed underground airway branch connecting `from_node -> to_node`.
#[derive(Debug, Clone, PartialEq)]
pub struct AirwayBranch {
    pub branch_id: String,
    pub from_node: String,
    pub to_node: String,
    /// Atkinson airway friction + shock resistance `R_e > 0` (`Pa·s²/m⁶`).
    pub resistance_atkinson: Qty<AtkinsonResistance>,
    /// Optional regulator shock resistance `R_reg >= 0` (`Pa·s²/m⁶`).
    pub regulator_resistance_atkinson: Qty<AtkinsonResistance>,
    /// Natural ventilation pressure boost `P_nvp` along `from -> to` (`Pa`).
    pub natural_vent_pressure_pa: Qty<PressurePa>,
    /// Optional monotonically non-increasing fan characteristic on this branch.
    pub fan_curve: Option<FanCurve>,
}

/// Optional fixed external inflow (`> 0`) or outflow (`< 0`) at a boundary portal junction.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeExternalFlow {
    pub node_id: String,
    pub net_inflow_m3_per_s: Qty<AirflowM3PerSec>,
}

/// Complete underground ventilation network specification (`NB-23.2`).
#[derive(Debug, Clone, PartialEq)]
pub struct VentilationNetworkInput {
    pub network_id: String,
    pub node_ids: Vec<String>,
    pub branches: Vec<AirwayBranch>,
    /// Optional fixed external boundary inflows/outflows (must satisfy `Σ b_v = 0` or refuse
    /// `FMINE-REF-101`). Leave empty for closed surface-atmosphere circulation networks.
    pub external_flows: Vec<NodeExternalFlow>,
}

/// Converged steady-state equilibrium solution for one airway branch.
#[derive(Debug, Clone, PartialEq)]
pub struct AirwayFlowReport {
    pub branch_id: String,
    pub from_node: String,
    pub to_node: String,
    pub flow_m3_per_s: Qty<AirflowM3PerSec>,
    pub friction_pressure_drop_pa: Qty<PressurePa>,
    pub fan_pressure_pa: Qty<PressurePa>,
    pub fan_air_power_kw: Qty<Kilowatts>,
    /// Diagonal self-sensitivity `∂Q_e / ∂R_e` (`(m³/s) / (Pa·s²/m⁶)`).
    pub self_resistance_sensitivity: Qty<FlowResistanceSens>,
}

/// Full underground ventilation equilibrium report with Kirchhoff closure proofs, exact
/// resistance sensitivity matrix `∂Q_i / ∂R_j`, and `INV-002`/`INV-011` flags permanently `false`.
#[derive(Debug, Clone, PartialEq)]
pub struct VentilationNetworkReport {
    pub network_id: String,
    pub node_count: usize,
    pub branch_count: usize,
    pub fundamental_cycle_count: usize,
    pub iterations: usize,
    pub co_content_watts: Qty<CoContentWatts>,
    pub max_kirchhoff_node_residual_m3_per_s: Qty<AirflowM3PerSec>,
    pub max_kirchhoff_loop_residual_pa: Qty<PressurePa>,
    pub total_fan_air_power_kw: Qty<Kilowatts>,
    pub branches: Vec<AirwayFlowReport>,
    /// Row-major `m × m` exact resistance sensitivity matrix: `sensitivity_dq_dr[i * m + j] = ∂Q_i / ∂R_j`.
    pub sensitivity_dq_dr: Vec<Qty<FlowResistanceSens>>,
    /// Permanently `false` (`INV-002`, `INV-011` read-only to OT).
    pub execution_authorized: bool,
    /// Permanently `false` (`INV-002`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

fn factor_spd_cholesky(a: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut l = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = a[i * n + j];
            for k in 0..j {
                sum -= l[i * n + k] * l[j * n + k];
            }
            if i == j {
                if !sum.is_finite() || sum <= 1e-18 {
                    return None;
                }
                l[i * n + j] = sqrt(sum);
            } else {
                l[i * n + j] = sum / l[j * n + j];
            }
        }
    }
    Some(l)
}

fn solve_spd_from_factor(l: &[f64], b: &[f64], n: usize) -> Vec<f64> {
    let mut y = vec![0.0_f64; n];
    for i in 0..n {
        let mut sum = b[i];
        for k in 0..i {
            sum -= l[i * n + k] * y[k];
        }
        y[i] = sum / l[i * n + i];
    }
    let mut x = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut sum = y[i];
        for k in (i + 1)..n {
            sum -= l[k * n + i] * x[k];
        }
        x[i] = sum / l[i * n + i];
    }
    x
}

fn solve_spd_cholesky(a: &[f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
    let l = factor_spd_cholesky(a, n)?;
    Some(solve_spd_from_factor(&l, b, n))
}

/// Solve an underground ventilation network by minimizing its strictly convex Atkinson co-content
/// energy functional over the spanning-tree fundamental cycle space (`NB-23.2` / `bd-s7mp.2`).
pub fn solve_ventilation_network(
    input: &VentilationNetworkInput,
) -> Result<VentilationNetworkReport, Refusal> {
    if input.network_id.trim().is_empty() {
        return Err(domain_err("ventilation: network_id must be non-empty"));
    }
    let n = input.node_ids.len();
    let m = input.branches.len();
    if !(2..=MAX_VENT_NODES).contains(&n) {
        return Err(domain_err(format!(
            "ventilation: node count {n} must lie in 2..={MAX_VENT_NODES}"
        )));
    }
    if !(1..=MAX_VENT_BRANCHES).contains(&m) {
        return Err(domain_err(format!(
            "ventilation: branch count {m} must lie in 1..={MAX_VENT_BRANCHES}"
        )));
    }

    let mut node_index: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, nid) in input.node_ids.iter().enumerate() {
        if nid.trim().is_empty() {
            return Err(domain_err("ventilation: node_id must be non-empty"));
        }
        if node_index.insert(nid.as_str(), idx).is_some() {
            return Err(domain_err(format!(
                "ventilation: duplicate node_id '{nid}'"
            )));
        }
    }

    let mut ext_b = vec![0.0_f64; n];
    for ef in &input.external_flows {
        let Some(&idx) = node_index.get(ef.node_id.as_str()) else {
            return Err(domain_err(format!(
                "ventilation: external flow references unknown node '{}'",
                ef.node_id
            )));
        };
        let q = ef.net_inflow_m3_per_s.value();
        if !q.is_finite() {
            return Err(domain_err("ventilation: external flow must be finite"));
        }
        ext_b[idx] += q;
    }
    let sum_ext: f64 = ext_b.iter().sum();
    let scale_ext: f64 = ext_b.iter().map(|v| v.abs()).sum::<f64>().max(1.0);
    if sum_ext.abs() > 1e-11 * scale_ext {
        return Err(conservation_err(format!(
            "ventilation: global external airflow imbalance Σ b_v = {sum_ext:.6e} m³/s != 0 (INV-005)"
        )));
    }

    let mut branch_ids: BTreeMap<&str, usize> = BTreeMap::new();
    let mut from_idx = Vec::with_capacity(m);
    let mut to_idx = Vec::with_capacity(m);
    let mut r_eff = Vec::with_capacity(m);
    let mut p_nvp = Vec::with_capacity(m);
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];

    for (e, br) in input.branches.iter().enumerate() {
        if br.branch_id.trim().is_empty() {
            return Err(domain_err("ventilation: branch_id must be non-empty"));
        }
        if branch_ids.insert(br.branch_id.as_str(), e).is_some() {
            return Err(domain_err(format!(
                "ventilation: duplicate branch_id '{}'",
                br.branch_id
            )));
        }
        let &u = node_index.get(br.from_node.as_str()).ok_or_else(|| {
            domain_err(format!(
                "ventilation: branch '{}' unknown from_node '{}'",
                br.branch_id, br.from_node
            ))
        })?;
        let &v = node_index.get(br.to_node.as_str()).ok_or_else(|| {
            domain_err(format!(
                "ventilation: branch '{}' unknown to_node '{}'",
                br.branch_id, br.to_node
            ))
        })?;
        if u == v {
            return Err(domain_err(format!(
                "ventilation: branch '{}' self-loop on node '{}'",
                br.branch_id, br.from_node
            )));
        }
        let r_air = br.resistance_atkinson.value();
        let r_reg = br.regulator_resistance_atkinson.value();
        let nvp = br.natural_vent_pressure_pa.value();
        if !r_air.is_finite() || r_air <= 0.0 || !r_reg.is_finite() || r_reg < 0.0 {
            return Err(domain_err(format!(
                "ventilation: branch '{}' requires resistance > 0 and regulator >= 0",
                br.branch_id
            )));
        }
        if !nvp.is_finite() {
            return Err(domain_err(format!(
                "ventilation: branch '{}' natural_vent_pressure_pa must be finite",
                br.branch_id
            )));
        }
        if let Some(fc) = &br.fan_curve {
            fc.validate(&br.branch_id)?;
        }
        from_idx.push(u);
        to_idx.push(v);
        r_eff.push(r_air + r_reg);
        p_nvp.push(nvp);
        adj[u].push((v, e));
        adj[v].push((u, e));
    }

    // Build deterministic BFS spanning tree rooted at node 0.
    let mut visited = vec![false; n];
    let mut parent_node: Vec<Option<usize>> = vec![None; n];
    let mut parent_edge: Vec<Option<usize>> = vec![None; n];
    let mut depth = vec![0usize; n];
    let mut bfs_order = Vec::with_capacity(n);
    let mut is_tree_edge = vec![false; m];

    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0usize);
    while let Some(u) = queue.pop_front() {
        bfs_order.push(u);
        for &(v, e) in &adj[u] {
            if !visited[v] {
                visited[v] = true;
                parent_node[v] = Some(u);
                parent_edge[v] = Some(e);
                depth[v] = depth[u] + 1;
                is_tree_edge[e] = true;
                queue.push_back(v);
            }
        }
    }
    if bfs_order.len() != n {
        return Err(conservation_err(format!(
            "ventilation: network '{}' is disconnected ({} of {} nodes reachable from '{}')",
            input.network_id,
            bfs_order.len(),
            n,
            input.node_ids[0]
        )));
    }

    // Solve exact initial Kirchhoff-feasible flow Q_0 on spanning tree (bottom-up from leaves).
    // Node balance convention: Σ_{to(e)=v} Q_e − Σ_{from(e)=v} Q_e + ext_b[v] = 0
    //   <=> net outflow from v equals ext_b[v].
    let mut q0 = vec![0.0_f64; m];
    let mut excess = ext_b.clone();
    for &u in bfs_order.iter().rev() {
        if let (Some(p), Some(e)) = (parent_node[u], parent_edge[u]) {
            // We need net outflow along edge e from u toward p to equal excess[u].
            // If e is directed u -> p, then Q_e = +excess[u]; if p -> u, Q_e = -excess[u].
            let dir_u_to_p = if from_idx[e] == u { 1.0 } else { -1.0 };
            q0[e] = dir_u_to_p * excess[u];
            excess[p] += excess[u];
            excess[u] = 0.0;
        }
    }

    // Build fundamental cycle matrix C (c rows × m cols, entries in {-1, 0, +1}).
    let chords: Vec<usize> = (0..m).filter(|&e| !is_tree_edge[e]).collect();
    let c = chords.len();
    let mut cycles = vec![0.0_f64; c * m];
    for (row, &chord_e) in chords.iter().enumerate() {
        cycles[row * m + chord_e] = 1.0;
        // Trace unique tree path from to_idx[chord_e] back to from_idx[chord_e] to close the cycle.
        let mut a = to_idx[chord_e];
        let mut b = from_idx[chord_e];
        let mut path_a = Vec::new(); // edges stepping from a up to LCA
        let mut path_b = Vec::new(); // edges stepping from b up to LCA
        while depth[a] > depth[b] {
            let e = parent_edge[a].unwrap_or(0);
            let p = parent_node[a].unwrap_or(0);
            let sign = if from_idx[e] == a && to_idx[e] == p {
                1.0
            } else {
                -1.0
            };
            path_a.push((e, sign));
            a = p;
        }
        while depth[b] > depth[a] {
            let e = parent_edge[b].unwrap_or(0);
            let p = parent_node[b].unwrap_or(0);
            // Moving from LCA down toward b (reversing b -> p step):
            let sign = if from_idx[e] == p && to_idx[e] == b {
                1.0
            } else {
                -1.0
            };
            path_b.push((e, sign));
            b = p;
        }
        while a != b {
            let ea = parent_edge[a].unwrap_or(0);
            let pa = parent_node[a].unwrap_or(0);
            let sa = if from_idx[ea] == a && to_idx[ea] == pa {
                1.0
            } else {
                -1.0
            };
            path_a.push((ea, sa));
            a = pa;

            let eb = parent_edge[b].unwrap_or(0);
            let pb = parent_node[b].unwrap_or(0);
            let sb = if from_idx[eb] == pb && to_idx[eb] == b {
                1.0
            } else {
                -1.0
            };
            path_b.push((eb, sb));
            b = pb;
        }
        for (e, s) in path_a.into_iter().chain(path_b) {
            cycles[row * m + e] = s;
        }
    }

    struct NetEval {
        q: Vec<f64>,
        phi: f64,
        d: Vec<f64>,
        g: Vec<f64>,
        fan_p: Vec<f64>,
    }

    let eval_network = |x: &[f64]| -> NetEval {
        let mut q = q0.clone();
        for row in 0..c {
            let xr = x[row];
            if xr != 0.0 {
                for e in 0..m {
                    let cij = cycles[row * m + e];
                    if cij != 0.0 {
                        q[e] += cij * xr;
                    }
                }
            }
        }
        let mut phi = 0.0_f64;
        let mut h = vec![0.0_f64; m];
        let mut d = vec![0.0_f64; m];
        let mut fan_p = vec![0.0_f64; m];
        for e in 0..m {
            let qe = q[e];
            let re = r_eff[e];
            let (pf, dpf, int_pf) = match &input.branches[e].fan_curve {
                Some(fc) => fc.eval(qe),
                None => (0.0, 0.0, 0.0),
            };
            fan_p[e] = pf;
            let abs_q = qe.abs();
            phi += (re / 3.0) * abs_q * abs_q * abs_q - p_nvp[e] * qe - int_pf;
            h[e] = re * qe * abs_q - p_nvp[e] - pf;
            d[e] = 2.0 * re * abs_q - dpf;
        }
        let mut g = vec![0.0_f64; c];
        for row in 0..c {
            let mut s = 0.0_f64;
            for e in 0..m {
                s += cycles[row * m + e] * h[e];
            }
            g[row] = s;
        }
        NetEval {
            q,
            phi,
            d,
            g,
            fan_p,
        }
    };

    let build_hessian = |d: &[f64], reg: f64| -> Vec<f64> {
        let mut hess = vec![0.0_f64; c * c];
        for r1 in 0..c {
            for r2 in 0..=r1 {
                let mut s = 0.0_f64;
                for e in 0..m {
                    let c1 = cycles[r1 * m + e];
                    let c2 = cycles[r2 * m + e];
                    if c1 != 0.0 && c2 != 0.0 {
                        s += c1 * d[e] * c2;
                    }
                }
                if r1 == r2 {
                    s += reg;
                }
                hess[r1 * c + r2] = s;
                hess[r2 * c + r1] = s;
            }
        }
        hess
    };

    let mut x = vec![0.0_f64; c];
    let mut iterations = 0usize;
    if c > 0 {
        // Seed slight non-zero loop flow if every branch starts at Q=0 with no linear fan slope,
        // so Hessian at iteration 0 is strictly positive definite.
        let mut converged = false;
        for iter in 1..=MAX_VENT_ITERATIONS {
            let ev = eval_network(&x);
            let g_inf = ev.g.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
            if g_inf <= 1e-11 {
                iterations = iter - 1;
                converged = true;
                break;
            }
            let max_d = ev.d.iter().fold(0.0_f64, |acc, &v| acc.max(v));
            let mut step = None;
            let mut reg = if max_d <= 1e-12 { 1e-3 } else { 0.0 };
            for _ in 0..10 {
                let hess = build_hessian(&ev.d, reg);
                let neg_g: Vec<f64> = ev.g.iter().map(|&v| -v).collect();
                if let Some(dx) = solve_spd_cholesky(&hess, &neg_g, c) {
                    step = Some(dx);
                    break;
                }
                reg = if reg == 0.0 {
                    1e-9 * max_d.max(1.0)
                } else {
                    reg * 100.0
                };
            }
            let dx = step.ok_or_else(|| {
                numeric_err("ventilation: cycle Hessian factorization failed during Newton solve")
            })?;
            let directional: f64 = ev.g.iter().zip(dx.iter()).map(|(&gi, &di)| gi * di).sum();
            if !directional.is_finite() || directional >= 0.0 {
                return Err(numeric_err(
                    "ventilation: non-descent Newton direction on co-content functional",
                ));
            }
            let mut alpha = 1.0_f64;
            let mut accepted = false;
            for _ in 0..40 {
                let x_cand: Vec<f64> = x
                    .iter()
                    .zip(dx.iter())
                    .map(|(&xi, &di)| xi + alpha * di)
                    .collect();
                let cand = eval_network(&x_cand);
                let g_cand_inf = cand.g.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
                if cand.phi <= ev.phi + 1e-4 * alpha * directional || g_cand_inf <= 1e-11 {
                    x = x_cand;
                    accepted = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !accepted {
                return Err(numeric_err(
                    "ventilation: backtracking line search failed to decrease co-content",
                ));
            }
            iterations = iter;
            let after = eval_network(&x);
            let g_after_inf = after.g.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
            if g_after_inf <= 1e-11 {
                converged = true;
                break;
            }
        }
        if !converged {
            return Err(numeric_err(
                "ventilation: co-content Newton solver did not reach 1e-11 loop residual within iteration cap",
            ));
        }
    }

    let final_ev = eval_network(&x);
    let q_star = final_ev.q;
    let phi_star = final_ev.phi;
    let d_star = final_ev.d;
    let g_star = final_ev.g;
    let fan_p_star = final_ev.fan_p;

    // Explicitly verify Kirchhoff node mass conservation at every junction (INV-005).
    let mut node_bal = ext_b.clone();
    for e in 0..m {
        node_bal[from_idx[e]] -= q_star[e];
        node_bal[to_idx[e]] += q_star[e];
    }
    let max_node_res = node_bal.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    if max_node_res > 1e-10 * scale_ext {
        return Err(conservation_err(format!(
            "ventilation: Kirchhoff node mass conservation violated (max residual = {max_node_res:.3e} m³/s)"
        )));
    }
    let max_loop_res = g_star.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    if max_loop_res > 1e-9 {
        return Err(numeric_err(format!(
            "ventilation: Kirchhoff loop pressure residual {max_loop_res:.3e} Pa exceeds 1e-9 Pa"
        )));
    }

    // Exact airway-resistance sensitivity matrix ∂Q_i / ∂R_j via Implicit Function Theorem:
    //   H(x*) (∂x*/∂R_j) = -(Q_j |Q_j|) C_{:, j},   ∂Q/∂R_j = Cᵀ (∂x*/∂R_j).
    // Factor the c×c cycle Hessian ONCE and reuse its Cholesky factor across all m branches.
    let mut sens = vec![0.0_f64; m * m];
    if c > 0 {
        let mut reg = 0.0_f64;
        let max_d = d_star.iter().fold(0.0_f64, |acc, &v| acc.max(v));
        let mut l_factor = None;
        for _ in 0..6 {
            let hess = build_hessian(&d_star, reg);
            if let Some(l) = factor_spd_cholesky(&hess, c) {
                l_factor = Some(l);
                break;
            }
            reg = if reg == 0.0 {
                1e-12 * max_d.max(1.0)
            } else {
                reg * 100.0
            };
        }
        let has_nonzero_flow = q_star.iter().any(|&q| q.abs() > 1e-12);
        match l_factor {
            Some(l) => {
                for j in 0..m {
                    let rhs: Vec<f64> = (0..c)
                        .map(|row| -q_star[j] * q_star[j].abs() * cycles[row * m + j])
                        .collect();
                    let sol = solve_spd_from_factor(&l, &rhs, c);
                    for i in 0..m {
                        let mut dq = 0.0_f64;
                        for row in 0..c {
                            dq += cycles[row * m + i] * sol[row];
                        }
                        sens[i * m + j] = dq;
                    }
                }
            }
            None if has_nonzero_flow => {
                return Err(numeric_err(
                    "ventilation: cycle Hessian singular at equilibrium; IFT resistance sensitivity unavailable",
                ));
            }
            None => {}
        }
    }

    let mut total_fan_kw = 0.0_f64;
    let mut branch_reports = Vec::with_capacity(m);
    for (e, br) in input.branches.iter().enumerate() {
        let qe = q_star[e];
        let dp_fric = r_eff[e] * qe * qe.abs();
        let pf = fan_p_star[e];
        let power_kw = if br.fan_curve.is_some() {
            (qe * pf) / 1000.0
        } else {
            0.0
        };
        total_fan_kw += power_kw;
        branch_reports.push(AirwayFlowReport {
            branch_id: br.branch_id.clone(),
            from_node: br.from_node.clone(),
            to_node: br.to_node.clone(),
            flow_m3_per_s: Qty::new(qe),
            friction_pressure_drop_pa: Qty::new(dp_fric),
            fan_pressure_pa: Qty::new(pf),
            fan_air_power_kw: Qty::new(power_kw),
            self_resistance_sensitivity: Qty::new(sens[e * m + e]),
        });
    }

    let mut enc = Encoder::new_frame(*b"VENT", 1);
    enc.put_str(&input.network_id);
    enc.put_u64(n as u64);
    enc.put_u64(m as u64);
    enc.put_u64(canon_bits(phi_star));
    for &qe in &q_star {
        enc.put_u64(canon_bits(qe));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(VentilationNetworkReport {
        network_id: input.network_id.clone(),
        node_count: n,
        branch_count: m,
        fundamental_cycle_count: c,
        iterations,
        co_content_watts: Qty::new(phi_star),
        max_kirchhoff_node_residual_m3_per_s: Qty::new(max_node_res),
        max_kirchhoff_loop_residual_pa: Qty::new(max_loop_res),
        total_fan_air_power_kw: Qty::new(total_fan_kw),
        branches: branch_reports,
        sensitivity_dq_dr: sens.into_iter().map(Qty::new).collect(),
        execution_authorized: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_airways_recover_exact_inverse_sqrt_flow_split_and_ift_sensitivity() {
        // Fan in trunk branch (Atm -> Intake) drives two parallel splits (R1 = 0.04, R2 = 0.16)
        // returning to Atm. Analytical split: Q1 / Q2 = sqrt(R2 / R1) = sqrt(0.16 / 0.04) = 2.0!
        // Equivalent parallel resistance: 1/sqrt(Req) = 1/0.2 + 1/0.4 = 7.5 => Req = 1/56.25.
        // Total resistance R_tot = R_trunk(0.02) + 1/56.25. With constant fan pressure P0 = 1200 Pa
        // (p1 = 0, p2 = 0): Q_tot = sqrt(1200 / R_tot)!
        let r_trunk = 0.02;
        let r1 = 0.04;
        let r2 = 0.16;
        let r_eq = 1.0 / ((1.0 / sqrt(r1) + 1.0 / sqrt(r2)) * (1.0 / sqrt(r1) + 1.0 / sqrt(r2)));
        let q_tot_exact = sqrt(1200.0 / (r_trunk + r_eq));
        let q1_exact = q_tot_exact * (2.0 / 3.0);
        let q2_exact = q_tot_exact * (1.0 / 3.0);

        let net = VentilationNetworkInput {
            network_id: "PARALLEL-ORACLE".to_string(),
            node_ids: vec!["ATM".into(), "INTAKE".into()],
            branches: vec![
                AirwayBranch {
                    branch_id: "TRUNK-FAN".into(),
                    from_node: "ATM".into(),
                    to_node: "INTAKE".into(),
                    resistance_atkinson: Qty::new(r_trunk),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: Some(FanCurve::Quadratic {
                        p0_pa: Qty::new(1200.0),
                        p1_pa_per_m3s: Qty::new(0.0),
                        p2_pa_per_m3s2: Qty::new(0.0),
                    }),
                },
                AirwayBranch {
                    branch_id: "SPLIT-1".into(),
                    from_node: "INTAKE".into(),
                    to_node: "ATM".into(),
                    resistance_atkinson: Qty::new(r1),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
                AirwayBranch {
                    branch_id: "SPLIT-2".into(),
                    from_node: "INTAKE".into(),
                    to_node: "ATM".into(),
                    resistance_atkinson: Qty::new(r2),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
            ],
            external_flows: Vec::new(),
        };
        let rep = solve_ventilation_network(&net).expect("parallel solve");
        assert!(rep.max_kirchhoff_node_residual_m3_per_s.value() <= 1e-12);
        assert!(rep.max_kirchhoff_loop_residual_pa.value() <= 1e-10);
        assert!((rep.branches[0].flow_m3_per_s.value() - q_tot_exact).abs() <= 1e-10);
        assert!((rep.branches[1].flow_m3_per_s.value() - q1_exact).abs() <= 1e-10);
        assert!((rep.branches[2].flow_m3_per_s.value() - q2_exact).abs() <= 1e-10);
        assert!(
            !rep.execution_authorized
                && !rep.geotechnical_signoff
                && !rep.regulatory_compliance_claim
        );

        // Verify exact ∂Q/∂R_e against centered finite differences <= 1e-7.
        let eps = 1e-6;
        let mut net_p = net.clone();
        let mut net_m = net.clone();
        net_p.branches[1].resistance_atkinson = Qty::new(r1 + eps);
        net_m.branches[1].resistance_atkinson = Qty::new(r1 - eps);
        let rp = solve_ventilation_network(&net_p).expect("plus");
        let rm = solve_ventilation_network(&net_m).expect("minus");
        let fd_dq1_dr1 = (rp.branches[1].flow_m3_per_s.value()
            - rm.branches[1].flow_m3_per_s.value())
            / (2.0 * eps);
        let ana = rep.branches[1].self_resistance_sensitivity.value();
        assert!((ana - fd_dq1_dr1).abs() / fd_dq1_dr1.abs().max(1e-6) <= 1e-7);
    }

    #[test]
    fn balanced_wheatstone_bridge_has_zero_diagonal_flow_and_refusals_work() {
        // Balanced Wheatstone bridge: R1*R4 = R2*R3 (0.04 * 0.12 == 0.08 * 0.06) => Q_diag == 0!
        let bridge = VentilationNetworkInput {
            network_id: "WHEATSTONE-BALANCED".to_string(),
            node_ids: vec!["S".into(), "A".into(), "B".into(), "T".into()],
            branches: vec![
                AirwayBranch {
                    branch_id: "FAN-RETURN".into(),
                    from_node: "T".into(),
                    to_node: "S".into(),
                    resistance_atkinson: Qty::new(0.01),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(50.0),
                    fan_curve: Some(FanCurve::Quadratic {
                        p0_pa: Qty::new(2200.0),
                        p1_pa_per_m3s: Qty::new(-2.0),
                        p2_pa_per_m3s2: Qty::new(-0.02),
                    }),
                },
                AirwayBranch {
                    branch_id: "B1-SA".into(),
                    from_node: "S".into(),
                    to_node: "A".into(),
                    resistance_atkinson: Qty::new(0.04),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
                AirwayBranch {
                    branch_id: "B2-SB".into(),
                    from_node: "S".into(),
                    to_node: "B".into(),
                    resistance_atkinson: Qty::new(0.08),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
                AirwayBranch {
                    branch_id: "B3-AT".into(),
                    from_node: "A".into(),
                    to_node: "T".into(),
                    resistance_atkinson: Qty::new(0.06),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
                AirwayBranch {
                    branch_id: "B4-BT".into(),
                    from_node: "B".into(),
                    to_node: "T".into(),
                    resistance_atkinson: Qty::new(0.12),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
                AirwayBranch {
                    branch_id: "DIAG-AB".into(),
                    from_node: "A".into(),
                    to_node: "B".into(),
                    resistance_atkinson: Qty::new(0.05),
                    regulator_resistance_atkinson: Qty::new(0.0),
                    natural_vent_pressure_pa: Qty::new(0.0),
                    fan_curve: None,
                },
            ],
            external_flows: Vec::new(),
        };
        let rep = solve_ventilation_network(&bridge).expect("balanced Wheatstone solve");
        assert!(rep.branches[5].flow_m3_per_s.value().abs() <= 1e-11);
        assert!(rep.max_kirchhoff_node_residual_m3_per_s.value() <= 1e-12);
        assert!(rep.max_kirchhoff_loop_residual_pa.value() <= 1e-10);

        // Planted negative control 1: non-monotonic fan-stall curve -> FMINE-REF-207.
        let mut stall = bridge.clone();
        stall.branches[0].fan_curve = Some(FanCurve::PiecewiseLinear {
            points: vec![
                FanCurvePoint {
                    flow_m3_per_s: Qty::new(0.0),
                    pressure_pa: Qty::new(1500.0),
                },
                FanCurvePoint {
                    flow_m3_per_s: Qty::new(40.0),
                    pressure_pa: Qty::new(1850.0), // rising slope = stall!
                },
                FanCurvePoint {
                    flow_m3_per_s: Qty::new(100.0),
                    pressure_pa: Qty::new(1200.0),
                },
            ],
        });
        assert_eq!(
            solve_ventilation_network(&stall)
                .expect_err("stall must refuse")
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );

        // Planted negative control 2: disconnected node -> FMINE-REF-101.
        let mut disc = bridge;
        disc.node_ids.push("ISOLATED".into());
        assert_eq!(
            solve_ventilation_network(&disc)
                .expect_err("disconnected must refuse")
                .code,
            RefusalCode::Conservation101.as_str()
        );
    }
}
