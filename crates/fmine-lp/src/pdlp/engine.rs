//! Scaling and the restarted PDHG loop behind `pdlp::solve`.
//! Determinism: DeterministicPerIsa (fixed-order sums at any thread count; `sqrt` and `powf`).

use std::ops::Range;

use fmine_evidence::Refusal;
use fmine_units::Qty;

use super::bound::Implied;
use super::mat::{Mat, chunks, even_pieces, fold, nnz_pieces, run, spmv, workers};
use super::{LpProblem, PdlpOptions, PdlpStatus, Progress, refuse};
use crate::rays::{certify_farkas_raw, certify_unboundedness_raw};

/// Iteration variant executed by [`run_pdlp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Classic restarted PDHG (Applegate et al. 2021 / cuPDLP).
    Standard,
    /// Halpern-anchored restarted PDHG (Lu & Yang 2024) with tightened gap termination.
    Halpern,
}

const RUIZ_ROUNDS: usize = 10;
const EVAL_EVERY: u64 = 64;
const RESTART_SUFFICIENT: f64 = 0.2;
const RESTART_NECESSARY: f64 = 0.8;
const RESTART_ARTIFICIAL: f64 = 0.36;
/// Restart displacements below this leave the primal weight alone.
const WEIGHT_MIN_MOVE: f64 = 1e-10;
/// After a candidate Farkas ray fails its certification, the evaluations to skip before trying again: one, then
/// doubling after each failure up to this.
const RAY_WAIT_MAX: u64 = 64;

/// The problem after scaling: `K = D_r A D_c`, `x = D_c x̃`, `y = D_r ỹ`.
struct Scaled {
    k: Mat,
    kt: Mat,
    c: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    l: Vec<f64>,
    u: Vec<f64>,
    dr: Vec<f64>,
    dc: Vec<f64>,
}

fn inverse_root(v: f64) -> f64 {
    if v > 0.0 { 1.0 / v.sqrt() } else { 1.0 }
}

/// Ruiz equilibration (`RUIZ_ROUNDS` rounds on the max norm), then one Pock–Chambolle round (α = 1).
fn scale(p: &LpProblem) -> Scaled {
    let mut k = p.a.clone();
    let (m, n) = (k.nrows(), k.ncols);
    let mut dr = vec![1.0f64; m];
    let mut dc = vec![1.0f64; n];
    for round in 0..=RUIZ_ROUNDS {
        let pock = round == RUIZ_ROUNDS;
        let mut rn = vec![0.0f64; m];
        let mut cn = vec![0.0f64; n];
        for (r, rv) in rn.iter_mut().enumerate() {
            let (cols, vals) = k.row(r);
            for (&j, &v) in cols.iter().zip(vals) {
                let a = v.abs();
                let cj = &mut cn[j as usize];
                if pock {
                    *rv += a;
                    *cj += a;
                } else {
                    *rv = rv.max(a);
                    *cj = cj.max(a);
                }
            }
        }
        let rs: Vec<f64> = rn.iter().map(|&v| inverse_root(v)).collect();
        let cs: Vec<f64> = cn.iter().map(|&v| inverse_root(v)).collect();
        for (r, &s) in rs.iter().enumerate() {
            for e in k.ptr[r]..k.ptr[r + 1] {
                let j = k.idx[e] as usize;
                k.val[e] *= s * cs[j];
            }
        }
        for (d, s) in dr.iter_mut().zip(&rs) {
            *d *= s;
        }
        for (d, s) in dc.iter_mut().zip(&cs) {
            *d *= s;
        }
    }
    let kt = k.transpose();
    let c = p.c.iter().zip(&dc).map(|(c, d)| c * d).collect();
    let lo = p.row_lo.iter().zip(&dr).map(|(b, d)| b * d).collect();
    let hi = p.row_hi.iter().zip(&dr).map(|(b, d)| b * d).collect();
    let l = p.col_lo.iter().zip(&dc).map(|(b, d)| b / d).collect();
    let u = p.col_hi.iter().zip(&dc).map(|(b, d)| b / d).collect();
    Scaled {
        k,
        kt,
        c,
        lo,
        hi,
        l,
        u,
        dr,
        dc,
    }
}

/// Each row's largest finite bound magnitude, as a 2-norm over rows.
fn bound_norm(lo: &[f64], hi: &[f64]) -> f64 {
    let mut s = 0.0f64;
    for (&l, &h) in lo.iter().zip(hi) {
        let mut b = 0.0f64;
        for v in [l, h] {
            if v.is_finite() {
                b = b.max(v.abs());
            }
        }
        s += b * b;
    }
    s.sqrt()
}

fn norm(v: &[f64]) -> f64 {
    v.iter().map(|a| a * a).sum::<f64>().sqrt()
}

/// One point's optimality measures: scaled residuals for the restart rule, unscaled relative ones for stopping.
#[derive(Debug, Clone, Copy)]
struct Measures {
    p2s: f64,
    d2s: f64,
    pobj: f64,
    dobj: f64,
    rel_p: f64,
    rel_d: f64,
    rel_gap: f64,
}

impl Measures {
    fn kkt(&self, omega: f64) -> f64 {
        let gap = self.pobj - self.dobj;
        (omega * self.p2s + self.d2s / omega + gap * gap).sqrt()
    }

    fn converged(&self, eps: f64, strict_gap: bool) -> bool {
        let gap_ok = if strict_gap {
            let denom = 1.0 + self.pobj.abs().max(self.dobj.abs());
            (self.pobj - self.dobj).abs() / denom <= eps
        } else {
            self.rel_gap <= eps
        };
        self.rel_p <= eps && self.rel_d <= eps && gap_ok
    }

    fn finite(&self) -> bool {
        [self.p2s, self.d2s, self.pobj, self.dobj]
            .iter()
            .all(|v| v.is_finite())
    }
}

/// A candidate Farkas ray in scaled units, `y − from` (or `y` alone), with `Kᵀ` of each part.
struct Ray<'a> {
    y: &'a [f64],
    from: Option<&'a [f64]>,
    kty: &'a [f64],
    kty_from: Option<&'a [f64]>,
}

/// A candidate primal recession ray in scaled units, `x − from` (or `x` alone), with `K` of each part.
struct PrimalRay<'a> {
    x: &'a [f64],
    from: Option<&'a [f64]>,
    kx: &'a [f64],
    kx_from: Option<&'a [f64]>,
}

/// A point `(x, y)` with its products `Kx` and `Kᵀy`, each entry multiplied by `mult` as it is read (the
/// average is stored as weighted sums).
struct Point<'a> {
    x: &'a [f64],
    y: &'a [f64],
    kx: &'a [f64],
    kty: &'a [f64],
    mult: f64,
}

struct Solver<'a> {
    s: Scaled,
    rows: Vec<Range<usize>>,
    cols: Vec<Range<usize>>,
    kp: Vec<Range<usize>>,
    ktp: Vec<Range<usize>>,
    bnorm: f64,
    cnorm: f64,
    p: &'a LpProblem,
}

impl Solver<'_> {
    fn measure(&self, pt: &Point<'_>) -> Result<Measures, Refusal> {
        let s = &self.s;
        let m = pt.mult;
        let row_parts = run(&self.rows, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let (mut p2s, mut p2u, mut g) = (0.0f64, 0.0f64, 0.0f64);
                    for i in ch {
                        let (kxi, yi) = (pt.kx[i] * m, pt.y[i] * m);
                        let viol = (s.lo[i] - kxi).max(kxi - s.hi[i]).max(0.0);
                        p2s += viol * viol;
                        let vu = viol / s.dr[i];
                        p2u += vu * vu;
                        if yi > 0.0 && s.lo[i].is_finite() {
                            g += yi * s.lo[i];
                        } else if yi < 0.0 && s.hi[i].is_finite() {
                            g += yi * s.hi[i];
                        }
                    }
                    [p2s, p2u, g]
                })
                .collect::<Vec<_>>()
        })?;
        let col_parts = run(&self.cols, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let (mut d2s, mut d2u, mut dcol, mut pobj) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
                    for j in ch {
                        let xj = pt.x[j] * m;
                        let r = s.c[j] - pt.kty[j] * m;
                        pobj += s.c[j] * xj;
                        let end = if r > 0.0 {
                            s.l[j]
                        } else if r < 0.0 {
                            s.u[j]
                        } else {
                            0.0
                        };
                        if end.is_finite() {
                            dcol += r * end;
                        } else {
                            d2s += r * r;
                            let ru = r / s.dc[j];
                            d2u += ru * ru;
                        }
                    }
                    [d2s, d2u, dcol, pobj]
                })
                .collect::<Vec<_>>()
        })?;
        let [p2s, p2u, g] = fold(row_parts);
        let [d2s, d2u, dcol, pobj] = fold(col_parts);
        let dobj = g + dcol;
        Ok(Measures {
            p2s,
            d2s,
            pobj,
            dobj,
            rel_p: p2u.sqrt() / (1.0 + self.bnorm),
            rel_d: d2u.sqrt() / (1.0 + self.cnorm),
            rel_gap: (pobj - dobj).abs() / (1.0 + pobj.abs() + dobj.abs()),
        })
    }

    /// The unscaled point, projected onto the column bounds against rounding in the unscaling.
    fn unscale(&self, pt: &Point<'_>) -> (Vec<f64>, Vec<f64>) {
        let s = &self.s;
        let x =
            pt.x.iter()
                .zip(&s.dc)
                .zip(self.p.col_lo.iter().zip(&self.p.col_hi))
                .map(|((v, d), (l, u))| (v * pt.mult * d).max(*l).min(*u))
                .collect();
        let y =
            pt.y.iter()
                .zip(&s.dr)
                .map(|(v, d)| v * pt.mult * d)
                .collect();
        (x, y)
    }

    /// Scaled multipliers `y`, unscaled.
    fn unscale_dual(&self, y: &[f64]) -> Vec<f64> {
        y.iter().zip(&self.s.dr).map(|(v, d)| v * d).collect()
    }

    /// The bound `ray` gives on `0·x` (`bound` module notes, with every cost zero), in plain arithmetic and scaled
    /// units, which leave it unchanged. Rows and columns whose needed side is infinite are left out, so a positive
    /// value only says the ray is worth certifying.
    fn ray_value(&self, ray: &Ray<'_>) -> Result<f64, Refusal> {
        let s = &self.s;
        let rows = fold(run(&self.rows, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let mut acc = 0.0f64;
                    for i in ch {
                        let d = ray.y[i] - ray.from.map_or(0.0, |f| f[i]);
                        let side = if d > 0.0 {
                            s.lo[i]
                        } else if d < 0.0 {
                            s.hi[i]
                        } else {
                            0.0
                        };
                        if side.is_finite() {
                            acc += d * side;
                        }
                    }
                    [acc]
                })
                .collect::<Vec<_>>()
        })?)[0];
        let cols = fold(run(&self.cols, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let mut acc = 0.0f64;
                    for j in ch {
                        let r = ray.kty_from.map_or(0.0, |f| f[j]) - ray.kty[j];
                        let end = if r > 0.0 {
                            s.l[j]
                        } else if r < 0.0 {
                            s.u[j]
                        } else {
                            0.0
                        };
                        if end.is_finite() {
                            acc += r * end;
                        }
                    }
                    [acc]
                })
                .collect::<Vec<_>>()
        })?)[0];
        Ok(rows + cols)
    }

    /// `ray`'s multipliers, unscaled.
    fn unscale_ray(&self, ray: &Ray<'_>) -> Vec<f64> {
        (0..ray.y.len())
            .map(|i| (ray.y[i] - ray.from.map_or(0.0, |f| f[i])) * self.s.dr[i])
            .collect()
    }

    /// Cheap `O(n + m)` pre-filter checking whether a scaled primal direction `dx` has negative
    /// objective slope `c·dx < 0` and small row recession violation relative to `‖dx‖₂`.
    fn primal_ray_promising(&self, ray: &PrimalRay<'_>) -> Result<bool, Refusal> {
        let s = &self.s;
        let [cd, dx2] = fold(run(&self.cols, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let (mut cd, mut dx2) = (0.0f64, 0.0f64);
                    for j in ch {
                        let d = ray.x[j] - ray.from.map_or(0.0, |f| f[j]);
                        // Respect column recession cone in the pre-filter.
                        let d =
                            if (d > 0.0 && s.u[j].is_finite()) || (d < 0.0 && s.l[j].is_finite()) {
                                0.0
                            } else {
                                d
                            };
                        cd += s.c[j] * d;
                        dx2 += d * d;
                    }
                    [cd, dx2]
                })
                .collect::<Vec<_>>()
        })?);
        if !(cd.is_finite() && dx2.is_finite()) || cd >= 0.0 || dx2 <= 0.0 {
            return Ok(false);
        }
        let [rv2] = fold(run(&self.rows, (), |range, ()| {
            chunks(range)
                .map(|ch| {
                    let mut acc = 0.0f64;
                    for i in ch {
                        let ad = ray.kx[i] - ray.kx_from.map_or(0.0, |f| f[i]);
                        let mut v = 0.0f64;
                        if s.hi[i].is_finite() && ad > 0.0 {
                            v = v.max(ad);
                        }
                        if s.lo[i].is_finite() && ad < 0.0 {
                            v = v.max(-ad);
                        }
                        acc += v * v;
                    }
                    [acc]
                })
                .collect::<Vec<_>>()
        })?);
        Ok(rv2.is_finite() && rv2 <= 1e-2 * dx2)
    }

    /// `ray`'s primal direction, unscaled (`d = D_c dx`).
    fn unscale_primal_ray(&self, ray: &PrimalRay<'_>) -> Vec<f64> {
        (0..ray.x.len())
            .map(|j| (ray.x[j] - ray.from.map_or(0.0, |f| f[j])) * self.s.dc[j])
            .collect()
    }
}

/// The multipliers with the highest dual objective seen at any evaluation, scaled, with that objective. Any
/// multipliers give a valid bound, so the best ones seen are worth certifying alongside the final ones.
struct BestDual {
    y: Vec<f64>,
    dobj: f64,
}

impl BestDual {
    fn offer(&mut self, me: &Measures, pt: &Point<'_>) {
        if me.dobj > self.dobj {
            self.dobj = me.dobj;
            for (b, v) in self.y.iter_mut().zip(pt.y) {
                *b = v * pt.mult;
            }
        }
    }
}

/// Result of running [`run_pdlp`], all coordinates unscaled.
pub(super) struct RunOutcome {
    pub(super) status: PdlpStatus,
    pub(super) x: Vec<f64>,
    pub(super) y: Vec<f64>,
    pub(super) best_y: Vec<f64>,
    pub(super) last: Progress,
    pub(super) infeasibility_ray: Option<Vec<f64>>,
    pub(super) unbounded_ray: Option<Vec<f64>>,
}

/// Runs PDLP (standard or Halpern-anchored) on `p`.
pub(super) fn run_pdlp(
    p: &LpProblem,
    o: &PdlpOptions,
    mode: Mode,
    observer: &mut dyn FnMut(&Progress) -> bool,
) -> Result<RunOutcome, Refusal> {
    let s = scale(p);
    let (m, n) = (p.rows(), p.cols());
    let w = workers(o.threads, p.nnz());
    let solver = Solver {
        rows: even_pieces(m, w),
        cols: even_pieces(n, w),
        kp: nnz_pieces(&s.k, w),
        ktp: nnz_pieces(&s.kt, w),
        bnorm: bound_norm(&p.row_lo, &p.row_hi),
        cnorm: norm(&p.c),
        s,
        p,
    };
    let s = &solver.s;

    let mut x: Vec<f64> =
        s.l.iter()
            .zip(&s.u)
            .map(|(l, u)| 0.0f64.max(*l).min(*u))
            .collect();
    let mut y = vec![0.0f64; m];
    let mut kx = vec![0.0f64; m];
    spmv(&s.k, &solver.kp, &x, &mut kx)?;
    let mut kty = vec![0.0f64; n];
    let (mut xn, mut yn, mut kxn, mut ktyn) = (
        vec![0.0f64; n],
        vec![0.0f64; m],
        vec![0.0f64; m],
        vec![0.0f64; n],
    );
    let (mut sx, mut sy, mut skx, mut skty) = (
        vec![0.0f64; n],
        vec![0.0f64; m],
        vec![0.0f64; m],
        vec![0.0f64; n],
    );
    let mut wsum = 0.0f64;

    let cn = norm(&s.c);
    let bn = bound_norm(&s.lo, &s.hi);
    let mut omega = if cn > WEIGHT_MIN_MOVE && bn > WEIGHT_MIN_MOVE {
        cn / bn
    } else {
        1.0
    };
    let kmax = s.k.val.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    let mut eta = if kmax > 0.0 { 1.0 / kmax } else { 1.0 };

    let (mut iters, mut restarts, mut since_restart) = (0u64, 0u64, 0u64);
    // Step attempts, rejected ones included, counted from 1: PDLP's `k` in its step-size rule.
    let mut attempts = 0u64;
    let start = solver.measure(&Point {
        x: &x,
        y: &y,
        kx: &kx,
        kty: &kty,
        mult: 1.0,
    })?;
    let mut kkt_restart = start.kkt(omega);
    let mut best = BestDual {
        y: y.clone(),
        dobj: start.dobj,
    };
    let mut prev_candidate = f64::INFINITY;
    let (mut x0, mut y0, mut kx0, mut kty0) = (x.clone(), y.clone(), kx.clone(), kty.clone());
    let eps = o.tolerance.value();
    let strict_gap = mode == Mode::Halpern;
    // Farkas & primal recession rays: evaluations still to skip, skip length, and shared implied bounds.
    let (mut ray_wait, mut ray_skip) = (0u64, 0u64);
    let (mut primal_ray_wait, mut primal_ray_skip) = (0u64, 0u64);
    let mut implied: Implied = None;

    let progress = |me: &Measures, iters: u64, restarts: u64, eta: f64, omega: f64| Progress {
        iterations: iters,
        restarts,
        primal_objective: Qty::new(me.pobj),
        dual_objective: Qty::new(me.dobj),
        relative_primal_residual: Qty::new(me.rel_p),
        relative_dual_residual: Qty::new(me.rel_d),
        relative_gap: Qty::new(me.rel_gap),
        step_size: Qty::new(eta),
        primal_weight: Qty::new(omega),
    };

    let status = loop {
        if iters >= o.max_iterations {
            break PdlpStatus::IterationLimit;
        }
        // One accepted PDHG step, shrinking eta until the adaptive rule accepts it.
        let used = loop {
            let (tau, sigma) = (eta / omega, eta * omega);
            let dx2 = fold(run(&solver.cols, &mut xn[..], |range, out: &mut [f64]| {
                let base = range.start;
                chunks(range)
                    .map(|ch| {
                        let mut acc = 0.0f64;
                        for j in ch {
                            let v = (x[j] - tau * (s.c[j] - kty[j])).max(s.l[j]).min(s.u[j]);
                            out[j - base] = v;
                            let d = v - x[j];
                            acc += d * d;
                        }
                        [acc]
                    })
                    .collect::<Vec<_>>()
            })?)[0];
            spmv(&s.k, &solver.kp, &xn, &mut kxn)?;
            let dy2 = fold(run(&solver.rows, &mut yn[..], |range, out: &mut [f64]| {
                let base = range.start;
                chunks(range)
                    .map(|ch| {
                        let mut acc = 0.0f64;
                        for i in ch {
                            let wv = y[i] - sigma * (2.0 * kxn[i] - kx[i]);
                            let at_lo = wv + sigma * s.lo[i];
                            let at_hi = wv + sigma * s.hi[i];
                            let v = if at_lo > 0.0 {
                                at_lo
                            } else if at_hi < 0.0 {
                                at_hi
                            } else {
                                0.0
                            };
                            out[i - base] = v;
                            let d = v - y[i];
                            acc += d * d;
                        }
                        [acc]
                    })
                    .collect::<Vec<_>>()
            })?)[0];
            spmv(&s.kt, &solver.ktp, &yn, &mut ktyn)?;
            let inter = fold(run(&solver.cols, (), |range, ()| {
                chunks(range)
                    .map(|ch| {
                        let mut acc = 0.0f64;
                        for j in ch {
                            acc += (xn[j] - x[j]) * (ktyn[j] - kty[j]);
                        }
                        [acc]
                    })
                    .collect::<Vec<_>>()
            })?)[0]
                .abs();
            let movement = 0.5 * (omega * dx2 + dy2 / omega);
            let limit = if inter > 0.0 {
                movement / inter
            } else {
                f64::INFINITY
            };
            attempts += 1;
            let k1 = (attempts + 1) as f64;
            let next = ((1.0 - k1.powf(-0.3)) * limit).min((1.0 + k1.powf(-0.6)) * eta);
            if eta <= limit {
                let used = eta;
                eta = next;
                break used;
            }
            eta = next;
            if !(eta.is_finite() && eta > 0.0) {
                return Err(refuse(format!(
                    "the PDHG step size became {eta} at step {iters}"
                )));
            }
        };

        if mode == Mode::Halpern {
            // Halpern anchoring toward the restart point `(x0, y0)`:
            // `z^{t+1} = (t/(t+1)) T_PDHG(z^t) + (1/(t+1)) z^{anchor}`.
            let t = (since_restart + 1) as f64;
            let beta = t / (t + 1.0);
            let alpha = 1.0 / (t + 1.0);
            run(
                &solver.cols,
                (&mut xn[..], &mut ktyn[..]),
                |range, (vx, vkty): (&mut [f64], &mut [f64])| {
                    let base = range.start;
                    for j in range {
                        vx[j - base] = beta * vx[j - base] + alpha * x0[j];
                        vkty[j - base] = beta * vkty[j - base] + alpha * kty0[j];
                    }
                },
            )?;
            run(
                &solver.rows,
                (&mut yn[..], &mut kxn[..]),
                |range, (vy, vkx): (&mut [f64], &mut [f64])| {
                    let base = range.start;
                    for i in range {
                        vy[i - base] = beta * vy[i - base] + alpha * y0[i];
                        vkx[i - base] = beta * vkx[i - base] + alpha * kx0[i];
                    }
                },
            )?;
        }

        run(
            &solver.cols,
            (&mut sx[..], &mut skty[..]),
            |range, (ax, akty): (&mut [f64], &mut [f64])| {
                let base = range.start;
                for j in range {
                    ax[j - base] += used * xn[j];
                    akty[j - base] += used * ktyn[j];
                }
            },
        )?;
        run(
            &solver.rows,
            (&mut sy[..], &mut skx[..]),
            |range, (ay, akx): (&mut [f64], &mut [f64])| {
                let base = range.start;
                for i in range {
                    ay[i - base] += used * yn[i];
                    akx[i - base] += used * kxn[i];
                }
            },
        )?;
        wsum += used;
        std::mem::swap(&mut x, &mut xn);
        std::mem::swap(&mut y, &mut yn);
        std::mem::swap(&mut kx, &mut kxn);
        std::mem::swap(&mut kty, &mut ktyn);
        iters += 1;
        since_restart += 1;

        if iters % EVAL_EVERY != 0 {
            continue;
        }
        let cur = Point {
            x: &x,
            y: &y,
            kx: &kx,
            kty: &kty,
            mult: 1.0,
        };
        let mc = solver.measure(&cur)?;
        let avg = Point {
            x: &sx,
            y: &sy,
            kx: &skx,
            kty: &skty,
            mult: 1.0 / wsum,
        };
        let ma = solver.measure(&avg)?;
        if !(mc.finite() && ma.finite()) {
            return Err(refuse(format!(
                "the PDHG iterate became non-finite by step {iters}"
            )));
        }
        best.offer(&mc, &cur);
        best.offer(&ma, &avg);
        if mc.converged(eps, strict_gap) {
            let (xo, yo) = solver.unscale(&cur);
            return Ok(RunOutcome {
                status: PdlpStatus::Optimal,
                x: xo,
                y: yo,
                best_y: solver.unscale_dual(&best.y),
                last: progress(&mc, iters, restarts, eta, omega),
                infeasibility_ray: None,
                unbounded_ray: None,
            });
        }
        if ma.converged(eps, strict_gap) {
            let (xo, yo) = solver.unscale(&avg);
            return Ok(RunOutcome {
                status: PdlpStatus::Optimal,
                x: xo,
                y: yo,
                best_y: solver.unscale_dual(&best.y),
                last: progress(&ma, iters, restarts, eta, omega),
                infeasibility_ray: None,
                unbounded_ray: None,
            });
        }
        let (kc, ka) = (mc.kkt(omega), ma.kkt(omega));
        let use_avg = ka < kc;
        let (cand, cand_kkt) = if use_avg { (ma, ka) } else { (mc, kc) };
        // Farkas rays: on an infeasible problem `y` runs off along one (Applegate, Lubin and Schudel 2021), so the
        // last step's change, the change since the restart and `y` itself point along it. The first whose plain
        // value is positive and that certifies (directly or after open-column shift) ends the run.
        if ray_wait > 0 {
            ray_wait -= 1;
        } else {
            let mut rays = vec![Ray {
                y: &y,
                from: Some(&yn),
                kty: &kty,
                kty_from: Some(&ktyn),
            }];
            if restarts > 0 {
                rays.push(Ray {
                    y: &y,
                    from: Some(&y0),
                    kty: &kty,
                    kty_from: Some(&kty0),
                });
            }
            rays.push(Ray {
                y: &y,
                from: None,
                kty: &kty,
                kty_from: None,
            });
            let mut tried = false;
            for ray in &rays {
                if solver.ray_value(ray)? > 0.0 {
                    tried = true;
                    let r = solver.unscale_ray(ray);
                    if let Some((cert_ray, _, _, _, _, _)) = certify_farkas_raw(p, &r, &mut implied)
                    {
                        let (xo, yo) = solver.unscale(&cur);
                        return Ok(RunOutcome {
                            status: PdlpStatus::Infeasible,
                            x: xo,
                            y: yo,
                            best_y: solver.unscale_dual(&best.y),
                            last: progress(&mc, iters, restarts, eta, omega),
                            infeasibility_ray: Some(cert_ray),
                            unbounded_ray: None,
                        });
                    }
                }
            }
            if tried {
                ray_skip = (2 * ray_skip).clamp(1, RAY_WAIT_MAX);
                ray_wait = ray_skip;
            }
        }
        // Primal recession rays: on an unbounded problem `x` diverges along `d ∈ rec(X)` with `c·d < 0`.
        if primal_ray_wait > 0 {
            primal_ray_wait -= 1;
        } else {
            let mut pr_rays = vec![PrimalRay {
                x: &x,
                from: Some(&xn),
                kx: &kx,
                kx_from: Some(&kxn),
            }];
            if restarts > 0 {
                pr_rays.push(PrimalRay {
                    x: &x,
                    from: Some(&x0),
                    kx: &kx,
                    kx_from: Some(&kx0),
                });
            }
            pr_rays.push(PrimalRay {
                x: &x,
                from: None,
                kx: &kx,
                kx_from: None,
            });
            let mut tried = false;
            for pr in &pr_rays {
                if solver.primal_ray_promising(pr)? {
                    tried = true;
                    let d = solver.unscale_primal_ray(pr);
                    if let Some((cert_ray, _, _, _, _)) = certify_unboundedness_raw(p, &d, true) {
                        let (xo, yo) = solver.unscale(&cur);
                        return Ok(RunOutcome {
                            status: PdlpStatus::Unbounded,
                            x: xo,
                            y: yo,
                            best_y: solver.unscale_dual(&best.y),
                            last: progress(&mc, iters, restarts, eta, omega),
                            infeasibility_ray: None,
                            unbounded_ray: Some(cert_ray),
                        });
                    }
                }
            }
            if tried {
                primal_ray_skip = (2 * primal_ray_skip).clamp(1, RAY_WAIT_MAX);
                primal_ray_wait = primal_ray_skip;
            }
        }
        if !observer(&progress(&cand, iters, restarts, eta, omega)) {
            let (xo, yo) = solver.unscale(if use_avg { &avg } else { &cur });
            return Ok(RunOutcome {
                status: PdlpStatus::Stopped,
                x: xo,
                y: yo,
                best_y: solver.unscale_dual(&best.y),
                last: progress(&cand, iters, restarts, eta, omega),
                infeasibility_ray: None,
                unbounded_ray: None,
            });
        }
        let restart = cand_kkt <= RESTART_SUFFICIENT * kkt_restart
            || (cand_kkt <= RESTART_NECESSARY * kkt_restart && cand_kkt > prev_candidate)
            || since_restart as f64 >= RESTART_ARTIFICIAL * iters as f64;
        if !restart {
            prev_candidate = cand_kkt;
            continue;
        }
        if use_avg {
            let inv = 1.0 / wsum;
            for (a, b) in x.iter_mut().zip(&sx) {
                *a = b * inv;
            }
            for (a, b) in y.iter_mut().zip(&sy) {
                *a = b * inv;
            }
            for (a, b) in kx.iter_mut().zip(&skx) {
                *a = b * inv;
            }
            for (a, b) in kty.iter_mut().zip(&skty) {
                *a = b * inv;
            }
        }
        let dxr = x
            .iter()
            .zip(&x0)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            .sqrt();
        let dyr = y
            .iter()
            .zip(&y0)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            .sqrt();
        if dxr > WEIGHT_MIN_MOVE && dyr > WEIGHT_MIN_MOVE {
            omega = (omega * dyr / dxr).sqrt();
            if mode == Mode::Halpern {
                omega = omega.clamp(1e-6, 1e6);
            }
        }
        if mode == Mode::Halpern {
            spmv(&s.k, &solver.kp, &x, &mut kx)?;
            spmv(&s.kt, &solver.ktp, &y, &mut kty)?;
        }
        x0.copy_from_slice(&x);
        y0.copy_from_slice(&y);
        kx0.copy_from_slice(&kx);
        kty0.copy_from_slice(&kty);
        for v in [&mut sx, &mut sy, &mut skx, &mut skty] {
            v.iter_mut().for_each(|e| *e = 0.0);
        }
        wsum = 0.0;
        kkt_restart = cand.kkt(omega);
        prev_candidate = f64::INFINITY;
        restarts += 1;
        since_restart = 0;
    };

    let cur = Point {
        x: &x,
        y: &y,
        kx: &kx,
        kty: &kty,
        mult: 1.0,
    };
    let mc = solver.measure(&cur)?;
    best.offer(&mc, &cur);
    if wsum > 0.0 {
        let avg = Point {
            x: &sx,
            y: &sy,
            kx: &skx,
            kty: &skty,
            mult: 1.0 / wsum,
        };
        let ma = solver.measure(&avg)?;
        best.offer(&ma, &avg);
        if ma.kkt(omega) < mc.kkt(omega) {
            let (xo, yo) = solver.unscale(&avg);
            let by = solver.unscale_dual(&best.y);
            return Ok(RunOutcome {
                status,
                x: xo,
                y: yo,
                best_y: by,
                last: progress(&ma, iters, restarts, eta, omega),
                infeasibility_ray: None,
                unbounded_ray: None,
            });
        }
    }
    let (xo, yo) = solver.unscale(&cur);
    let by = solver.unscale_dual(&best.y);
    Ok(RunOutcome {
        status,
        x: xo,
        y: yo,
        best_y: by,
        last: progress(&mc, iters, restarts, eta, omega),
        infeasibility_ray: None,
        unbounded_ray: None,
    })
}
