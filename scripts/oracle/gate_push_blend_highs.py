#!/usr/bin/env python3
"""Independent lab-lane HiGHS oracle for GATE-PUSH-BLEND (BD-252, plan §15.5 & §15.11).

Shares ZERO code with Rust crates. Formulates each blending, refractory-window, POX-split,
and multi-period stockpile (binned-LP + McCormick bilinear relaxation) problem directly
from raw physical/economic inputs and solves every LP independently via
`scipy.optimize.linprog(..., method="highs")`.

Writes the pinned oracle fixture `fixtures/fmine-optimize/gate_push_blend_highs.json` so
`crates/fmine-optimize/tests/gate_push_blend_oracles.rs` can verify:
  1. HiGHS parity <= 1e-7 across multi-parcel blends (objectives & shadow prices),
     Carlin refractory two-sided blend windows, Pueblo Viejo POX route splits, and
     multi-period stockpile binned/McCormick LPs.
  2. Binned-LP vs McCormick relaxation gap <= 1% on refined grade-bin discretizations
     (while coarse K=1 honestly exceeds 1%).

Usage:
  python3 -I scripts/oracle/gate_push_blend_highs.py
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import numpy as np
import scipy
from scipy.optimize import linprog


def solve_max_lp(
    c: list[float],
    a_ub: list[list[float]],
    b_ub: list[float],
    bounds: list[tuple[float, float | None]] | None = None,
) -> dict[str, Any]:
    """Solve max c^T x  s.t.  A_ub x <= b_ub, x >= 0 via HiGHS."""
    c_arr = -np.asarray(c, dtype=np.float64)
    a_arr = np.asarray(a_ub, dtype=np.float64)
    b_arr = np.asarray(b_ub, dtype=np.float64)
    bnds = bounds if bounds is not None else [(0.0, None)] * len(c)
    res = linprog(c_arr, A_ub=a_arr, b_ub=b_arr, bounds=bnds, method="highs")
    if res.status != 0:
        raise RuntimeError(f"HiGHS failed: status={res.status} msg={res.message}")
    # Since we minimized -c^T x subject to A x <= b, HiGHS ineqlin.marginals are
    # d(-obj)/db <= 0, so the maximization shadow price d(+obj)/db is -marginal >= 0.
    shadow = [float(-m) for m in res.ineqlin.marginals]
    return {
        "status": int(res.status),
        "objective": float(-res.fun),
        "primal": [float(v) for v in res.x],
        "shadow_prices": shadow,
    }


def solve_lane_blend_case(
    name: str,
    price: float,
    selling_cost: float,
    milling_cost: float,
    recovery: float,
    mill_cap: float,
    market_cap: float,
    grades: list[float],
    tonnes: list[float],
    imp_max: float | None = None,
    imp_fracs: list[float] | None = None,
    energy_budget: float | None = None,
    energy_per_t: list[float] | None = None,
) -> dict[str, Any]:
    """Independent HiGHS model for N-parcel Lane multi-constraint blend LP."""
    n = len(grades)
    net_price = price - selling_cost
    rec_grades = [g * recovery for g in grades]
    c = [net_price * rg - milling_cost for rg in rec_grades]

    rows: list[list[float]] = []
    rhs: list[float] = []
    row_names: list[str] = []

    # Row 0: mill tonnes
    rows.append([1.0] * n)
    rhs.append(mill_cap)
    row_names.append("mill")

    # Row 1: market metal
    rows.append(list(rec_grades))
    rhs.append(market_cap)
    row_names.append("market")

    # Optional impurity excess: sum (a_i - a_max) x_i <= 0
    imp_row_idx = None
    if imp_max is not None and imp_fracs is not None:
        imp_row_idx = len(rows)
        rows.append([a - imp_max for a in imp_fracs])
        rhs.append(0.0)
        row_names.append("impurity")

    # Optional grinding energy budget: sum e_i x_i <= E_max
    eng_row_idx = None
    if energy_budget is not None and energy_per_t is not None:
        eng_row_idx = len(rows)
        rows.append(list(energy_per_t))
        rhs.append(energy_budget)
        row_names.append("energy")

    # Parcel upper bounds x_i <= T_i
    for i, t_cap in enumerate(tonnes):
        row = [0.0] * n
        row[i] = 1.0
        rows.append(row)
        rhs.append(t_cap)
        row_names.append(f"parcel_{i}")

    sol = solve_max_lp(c, rows, rhs)
    shadow = sol["shadow_prices"]
    return {
        "name": name,
        "kind": "lane_multi_blend",
        "parcels": n,
        "objective": sol["objective"],
        "mill_shadow_price": shadow[0],
        "market_shadow_price": shadow[1],
        "impurity_shadow_price": shadow[imp_row_idx] if imp_row_idx is not None else None,
        "energy_shadow_price": shadow[eng_row_idx] if eng_row_idx is not None else None,
        "primal": sol["primal"],
    }


def solve_carlin_goldstrike_roaster_case() -> dict[str, Any]:
    """Independent HiGHS model for Carlin Goldstrike Roaster Table 13-7 blend (4 parcels)."""
    # Table 13-7 limits: SS in [0.8, 1.8]%, CO3 >= 14.0%, TCM in [0.8, 1.2]%, As <= 1800 ppm, cap 1000 t.
    tonnes = [500.0, 500.0, 400.0, 400.0]
    margins = [130.0, 115.0, 80.0, 60.0]
    ss = [2.4, 1.9, 0.7, 0.5]
    co3 = [12.0, 15.0, 17.0, 18.0]
    tcm = [1.3, 1.0, 0.9, 0.7]
    ars = [2100.0, 1400.0, 700.0, 400.0]
    cap = 1000.0
    n = len(tonnes)

    rows: list[list[float]] = [
        [1.0] * n,  # total <= 1000
        [0.8 - v for v in ss],  # SS >= 0.8
        [v - 1.8 for v in ss],  # SS <= 1.8
        [14.0 - v for v in co3],  # CO3 >= 14.0
        [0.8 - v for v in tcm],  # TCM >= 0.8
        [v - 1.2 for v in tcm],  # TCM <= 1.2
        [v - 1800.0 for v in ars],  # As <= 1800
    ]
    rhs = [cap, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    for i, t in enumerate(tonnes):
        r = [0.0] * n
        r[i] = 1.0
        rows.append(r)
        rhs.append(t)

    sol = solve_max_lp(margins, rows, rhs)
    return {
        "name": "carlin_goldstrike_roaster_table_13_7_4parcel",
        "kind": "carlin_refractory_blend",
        "objective": sol["objective"],
        "primal": sol["primal"],
    }


def solve_pueblo_viejo_pox_split_case() -> dict[str, Any]:
    """Independent HiGHS model for Pueblo Viejo E265 Direct POX vs Float+POX split LP."""
    # Variables: [d_0, f_0, d_1, f_1, d_2, f_2]
    avail = [600.0, 800.0, 500.0]
    s_frac = [0.05, 0.0904, 0.075]
    eta_s = [0.85, 0.80, 0.82]
    m_pull = [0.45, 0.45, 0.42]
    d_margin = [72.0, 50.0, 65.0]
    f_margin = [64.0, 58.0, 61.0]
    sulfur_cap = 80.0
    solids_cap = 1000.0
    float_cap = 1200.0

    n = len(avail)
    c: list[float] = []
    for i in range(n):
        c.extend([d_margin[i], f_margin[i]])

    rows: list[list[float]] = []
    rhs: list[float] = []
    # Parcel availability d_i + f_i <= avail_i
    for i in range(n):
        row = [0.0] * (2 * n)
        row[2 * i] = 1.0
        row[2 * i + 1] = 1.0
        rows.append(row)
        rhs.append(avail[i])

    # Autoclave sulfur cap: sum (s_i d_i + s_i * eta_s_i * f_i) <= sulfur_cap
    s_row: list[float] = []
    for i in range(n):
        s_row.extend([s_frac[i], s_frac[i] * eta_s[i]])
    rows.append(s_row)
    rhs.append(sulfur_cap)

    # Autoclave solids cap: sum (d_i + m_pull_i * f_i) <= solids_cap
    sol_row: list[float] = []
    for i in range(n):
        sol_row.extend([1.0, m_pull[i]])
    rows.append(sol_row)
    rhs.append(solids_cap)

    # Flotation feed cap: sum f_i <= float_cap
    fl_row: list[float] = []
    for i in range(n):
        fl_row.extend([0.0, 1.0])
    rows.append(fl_row)
    rhs.append(float_cap)

    sol = solve_max_lp(c, rows, rhs)
    return {
        "name": "pueblo_viejo_pox_split_3parcel",
        "kind": "pueblo_viejo_pox_split",
        "objective": sol["objective"],
        "primal": sol["primal"],
    }


def solve_stockpile_pair_highs(
    name: str,
    periods: list[dict[str, Any]],
    bins: list[dict[str, Any]],
    total_cap: float,
) -> dict[str, Any]:
    """Independently build and solve BOTH the fixed-grade binned LP and the exact
    McCormick bilinear relaxation LP in HiGHS, plus exact nonlinear replay."""
    t_cnt = len(periods)
    k_cnt = len(bins)

    # Assign each parcel to first containing bin
    p_bin: list[list[int]] = []
    avail_t = [float(b["opening_dry_tonnes"]) for b in bins]
    avail_m = [float(b["opening_dry_tonnes"]) * float(b["opening_grade"]) for b in bins]
    for per in periods:
        pb = []
        for par in per["parcels"]:
            g = float(par["grade"])
            idx = next(i for i, b in enumerate(bins) if b["min_grade"] <= g <= b["max_grade"])
            pb.append(idx)
            avail_t[idx] += float(par["dry_tonnes"])
            avail_m[idx] += float(par["dry_tonnes"]) * g
        p_bin.append(pb)

    nominal = []
    for k, b in enumerate(bins):
        if b.get("nominal_grade") is not None:
            nominal.append(float(b["nominal_grade"]))
        elif avail_t[k] > 0.0:
            nominal.append(avail_m[k] / avail_t[k])
        else:
            nominal.append(0.5 * (b["min_grade"] + b["max_grade"]))

    r_max = [[0.0] * k_cnt for _ in range(t_cnt)]
    s_max = [[0.0] * k_cnt for _ in range(t_cnt)]
    cum_sup = [float(b["opening_dry_tonnes"]) for b in bins]
    for t, per in enumerate(periods):
        for p, par in enumerate(per["parcels"]):
            cum_sup[p_bin[t][p]] += float(par["dry_tonnes"])
        for k in range(k_cnt):
            r_max[t][k] = min(float(per["mill_cap"]), cum_sup[k])
            s_max[t][k] = min(total_cap, cum_sup[k])

    # ---- 1. Binned LP ----
    c_b: list[float] = []
    x_b: list[list[int]] = []
    s_b: list[list[int]] = []
    r_b: list[list[int]] = []
    for t, per in enumerate(periods):
        df = per["df"]
        mrev = per["net_price"] * per["rec"]
        xt, st = [], []
        for par in per["parcels"]:
            xt.append(len(c_b))
            c_b.append(df * (mrev * par["grade"] - per["c_mill"] - par["c_mine"]))
            st.append(len(c_b))
            c_b.append(-df * par["c_mine"])
        rt = []
        for k in range(k_cnt):
            rt.append(len(c_b))
            c_b.append(df * (mrev * nominal[k] - per["c_mill"] - per["c_reh"]))
        x_b.append(xt)
        s_b.append(st)
        r_b.append(rt)

    nb = len(c_b)
    rows_b: list[list[float]] = []
    rhs_b: list[float] = []
    for t, per in enumerate(periods):
        for p, par in enumerate(per["parcels"]):
            row = [0.0] * nb
            row[x_b[t][p]] = 1.0
            row[s_b[t][p]] = 1.0
            rows_b.append(row)
            rhs_b.append(par["dry_tonnes"])
        row = [0.0] * nb
        for p in range(len(per["parcels"])):
            row[x_b[t][p]] = 1.0
        for k in range(k_cnt):
            row[r_b[t][k]] = 1.0
        rows_b.append(row)
        rhs_b.append(per["mill_cap"])

        tot_row = [0.0] * nb
        tot_open = 0.0
        for k in range(k_cnt):
            neg_inv = [0.0] * nb
            for tau in range(t + 1):
                for p in range(len(periods[tau]["parcels"])):
                    if p_bin[tau][p] == k:
                        neg_inv[s_b[tau][p]] -= 1.0
                        tot_row[s_b[tau][p]] += 1.0
                neg_inv[r_b[tau][k]] += 1.0
                tot_row[r_b[tau][k]] -= 1.0
            rows_b.append(neg_inv)
            rhs_b.append(bins[k]["opening_dry_tonnes"])
            tot_open += bins[k]["opening_dry_tonnes"]
        rows_b.append(tot_row)
        rhs_b.append(total_cap - tot_open)

    sol_b = solve_max_lp(c_b, rows_b, rhs_b)

    # Exact nonlinear replay of HiGHS binned primal
    inv_t = [float(b["opening_dry_tonnes"]) for b in bins]
    inv_m = [float(b["opening_dry_tonnes"]) * float(b["opening_grade"]) for b in bins]
    replay_npv = 0.0
    for t, per in enumerate(periods):
        mrev = per["net_price"] * per["rec"]
        dir_t = dir_m = mine_c = 0.0
        add_t = [0.0] * k_cnt
        add_m = [0.0] * k_cnt
        for p, par in enumerate(per["parcels"]):
            xv = sol_b["primal"][x_b[t][p]]
            sv = sol_b["primal"][s_b[t][p]]
            dir_t += xv
            dir_m += xv * par["grade"]
            mine_c += (xv + sv) * par["c_mine"]
            k = p_bin[t][p]
            add_t[k] += sv
            add_m[k] += sv * par["grade"]
        rec_t = rec_m = 0.0
        for k in range(k_cnt):
            rv = sol_b["primal"][r_b[t][k]]
            pt = inv_t[k] + add_t[k]
            pm = inv_m[k] + add_m[k]
            zv = (pm / pt) * rv if (rv > 0.0 and pt > 0.0) else 0.0
            inv_t[k] = pt - rv
            inv_m[k] = pm - zv
            rec_t += rv
            rec_m += zv
        cf = (
            mrev * (dir_m + rec_m)
            - per["c_mill"] * (dir_t + rec_t)
            - per["c_reh"] * rec_t
            - mine_c
        )
        replay_npv += per["df"] * cf

    # ---- 2. McCormick Bilinear Relaxation LP ----
    c_m: list[float] = []
    x_m: list[list[int]] = []
    s_m: list[list[int]] = []
    r_m: list[list[int]] = []
    z_m: list[list[int | None]] = []
    d_m: list[list[int | None]] = []
    for t, per in enumerate(periods):
        df = per["df"]
        mrev = per["net_price"] * per["rec"]
        xt, st = [], []
        for par in per["parcels"]:
            xt.append(len(c_m))
            c_m.append(df * (mrev * par["grade"] - per["c_mill"] - par["c_mine"]))
            st.append(len(c_m))
            c_m.append(-df * par["c_mine"])
        rt, zt, dt = [], [], []
        for k, b in enumerate(bins):
            dg = b["max_grade"] - b["min_grade"]
            active = (r_max[t][k] > 0.0) or (s_max[t][k] > 0.0)
            if dg == 0.0 or not active:
                rt.append(len(c_m))
                c_m.append(df * (mrev * b["min_grade"] - per["c_mill"] - per["c_reh"]))
                zt.append(None)
                dt.append(None)
            else:
                rt.append(len(c_m))
                c_m.append(-df * (per["c_mill"] + per["c_reh"]))
                zt.append(len(c_m))
                c_m.append(df * mrev)
                dt.append(len(c_m))
                c_m.append(0.0)
        x_m.append(xt)
        s_m.append(st)
        r_m.append(rt)
        z_m.append(zt)
        d_m.append(dt)

    nm = len(c_m)
    rows_m: list[list[float]] = []
    rhs_m: list[float] = []
    for t, per in enumerate(periods):
        for p, par in enumerate(per["parcels"]):
            row = [0.0] * nm
            row[x_m[t][p]] = 1.0
            row[s_m[t][p]] = 1.0
            rows_m.append(row)
            rhs_m.append(par["dry_tonnes"])
        row = [0.0] * nm
        for p in range(len(per["parcels"])):
            row[x_m[t][p]] = 1.0
        for k in range(k_cnt):
            row[r_m[t][k]] = 1.0
        rows_m.append(row)
        rhs_m.append(per["mill_cap"])

        tot_row = [0.0] * nm
        tot_open = 0.0
        for k, b in enumerate(bins):
            g_lo = b["min_grade"]
            g_hi = b["max_grade"]
            dg = g_hi - g_lo
            i0 = b["opening_dry_tonnes"]
            q0 = i0 * b["opening_grade"]
            tot_open += i0

            di = [0.0] * nm
            dq = [0.0] * nm
            for tau in range(t + 1):
                for p, par in enumerate(periods[tau]["parcels"]):
                    if p_bin[tau][p] == k:
                        di[s_m[tau][p]] += 1.0
                        tot_row[s_m[tau][p]] += 1.0
                        dq[s_m[tau][p]] += par["grade"]
                di[r_m[tau][k]] -= 1.0
                tot_row[r_m[tau][k]] -= 1.0
                zc_tau = z_m[tau][k]
                if zc_tau is not None:
                    dq[zc_tau] -= 1.0
                else:
                    dq[r_m[tau][k]] -= g_lo

            rows_m.append([-v for v in di])
            rhs_m.append(i0)

            zc = z_m[t][k]
            dc = d_m[t][k]
            if zc is None or dc is None:
                continue

            rc = r_m[t][k]
            rcap = r_max[t][k]
            scap = s_max[t][k]

            row_d = [0.0] * nm
            row_d[dc] = 1.0
            rows_m.append(row_d)
            rhs_m.append(dg)

            for coeffs, bval in (
                ([(zc, -1.0), (rc, g_lo)], 0.0),
                ([(zc, 1.0), (rc, -g_hi)], 0.0),
                ([(zc, -1.0), (rc, g_hi), (dc, rcap)], dg * rcap),
                ([(zc, 1.0), (rc, -g_lo), (dc, -rcap)], 0.0),
            ):
                rr = [0.0] * nm
                for idx, val in coeffs:
                    rr[idx] += val
                rows_m.append(rr)
                rhs_m.append(bval)

            # MQ1..MQ4
            rows_m.append([-dq[j] + g_lo * di[j] for j in range(nm)])
            rhs_m.append(q0 - g_lo * i0)

            rows_m.append([dq[j] - g_hi * di[j] for j in range(nm)])
            rhs_m.append(g_hi * i0 - q0)

            mq3 = [-dq[j] + g_hi * di[j] for j in range(nm)]
            mq3[dc] += scap
            rows_m.append(mq3)
            rhs_m.append(dg * scap + q0 - g_hi * i0)

            mq4 = [dq[j] - g_lo * di[j] for j in range(nm)]
            mq4[dc] -= scap
            rows_m.append(mq4)
            rhs_m.append(g_lo * i0 - q0)

        rows_m.append(tot_row)
        rhs_m.append(total_cap - tot_open)

    sol_m = solve_max_lp(c_m, rows_m, rhs_m)
    gap_abs = sol_m["objective"] - replay_npv
    gap_rel = gap_abs / sol_m["objective"] if sol_m["objective"] > 0.0 else 0.0
    return {
        "name": name,
        "kind": "stockpile_binned_vs_mccormick",
        "bin_count": k_cnt,
        "binned_lp_objective": sol_b["objective"],
        "binned_exact_replay_objective": replay_npv,
        "mccormick_upper_bound": sol_m["objective"],
        "absolute_gap": gap_abs,
        "relative_gap": gap_rel,
        "meets_one_percent_gate": gap_rel <= 0.01,
    }


def make_uniform_bins(lo: float, hi: float, k: int) -> list[dict[str, Any]]:
    w = (hi - lo) / k
    out = []
    for i in range(k):
        a = lo + i * w
        b = hi if i + 1 == k else lo + (i + 1) * w
        out.append({
            "min_grade": a,
            "max_grade": b,
            "opening_dry_tonnes": 0.0,
            "opening_grade": a,
        })
    return out


def dense_periods() -> list[dict[str, Any]]:
    return [
        {
            "df": 1.0,
            "net_price": 100.0,
            "rec": 0.9,
            "c_mill": 25.0,
            "c_reh": 5.0,
            "mill_cap": 100.0,
            "parcels": [
                {"grade": g, "dry_tonnes": 25.0, "c_mine": 10.0}
                for g in [4.9, 4.6, 4.2, 3.8, 3.3, 2.9, 2.6, 2.2, 1.7, 1.2]
            ],
        },
        {
            "df": 0.9,
            "net_price": 100.0,
            "rec": 0.9,
            "c_mill": 25.0,
            "c_reh": 5.0,
            "mill_cap": 100.0,
            "parcels": [
                {"grade": g, "dry_tonnes": 15.0, "c_mine": 10.0}
                for g in [3.6, 2.7, 1.9, 1.3]
            ],
        },
    ]


def opening_partial_periods(k: int) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    bins = make_uniform_bins(1.0, 5.0, k)
    # Place 25 t @ 2.4 g/t and 20 t @ 3.6 g/t into their containing bins.
    for grade, tonnes in ((2.4, 25.0), (3.6, 20.0)):
        idx = next(i for i, b in enumerate(bins) if b["min_grade"] <= grade <= b["max_grade"])
        bins[idx]["opening_dry_tonnes"] = tonnes
        bins[idx]["opening_grade"] = grade
    periods = [
        {
            "df": 1.0,
            "net_price": 100.0,
            "rec": 0.9,
            "c_mill": 25.0,
            "c_reh": 5.0,
            "mill_cap": 90.0,
            "parcels": [
                {"grade": 5.0, "dry_tonnes": 50.0, "c_mine": 10.0},
                {"grade": 4.0, "dry_tonnes": 50.0, "c_mine": 10.0},
                {"grade": 3.0, "dry_tonnes": 40.0, "c_mine": 10.0},
                {"grade": 2.0, "dry_tonnes": 40.0, "c_mine": 10.0},
                {"grade": 1.0, "dry_tonnes": 40.0, "c_mine": 10.0},
            ],
        },
        {
            "df": 0.9,
            "net_price": 100.0,
            "rec": 0.9,
            "c_mill": 25.0,
            "c_reh": 5.0,
            "mill_cap": 70.0,
            "parcels": [
                {"grade": 3.5, "dry_tonnes": 30.0, "c_mine": 10.0},
                {"grade": 1.5, "dry_tonnes": 30.0, "c_mine": 10.0},
            ],
        },
    ]
    return periods, bins


def main() -> None:
    cases: list[dict[str, Any]] = []

    # 1. Exact tests/planning/lane_multi_blend.json 4-parcel multi-constraint blend
    cases.append(
        solve_lane_blend_case(
            name="lane_multi_blend_4parcel",
            price=100.0,
            selling_cost=0.0,
            milling_cost=20.0,
            recovery=1.0,
            mill_cap=10.0,
            market_cap=6.0,
            grades=[0.2, 0.4, 0.8, 1.0],
            tonnes=[8.0, 6.0, 4.0, 3.0],
            imp_max=0.02,
            imp_fracs=[0.005, 0.015, 0.05, 0.06],
            energy_budget=150.0,
            energy_per_t=[10.0, 25.0, 15.0, 50.0],
        )
    )

    # 2. 8-parcel blend with mill + market + impurity + energy
    cases.append(
        solve_lane_blend_case(
            name="lane_multi_blend_8parcel",
            price=30.0,
            selling_cost=5.0,
            milling_cost=12.0,
            recovery=0.9,
            mill_cap=18.0,
            market_cap=42.0,
            grades=[1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5],
            tonnes=[5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0],
            imp_max=0.025,
            imp_fracs=[0.004, 0.008, 0.012, 0.018, 0.024, 0.032, 0.045, 0.060],
            energy_budget=300.0,
            energy_per_t=[12.0, 13.0, 15.0, 16.0, 18.0, 20.0, 22.0, 26.0],
        )
    )

    # 3. 16-parcel (MAX_BLEND_BINS) non-degenerate blend with independent grade, impurity, and hardness
    cases.append(
        solve_lane_blend_case(
            name="lane_multi_blend_16parcel",
            price=40.0,
            selling_cost=4.0,
            milling_cost=15.0,
            recovery=0.85,
            mill_cap=30.0,
            market_cap=68.0,
            grades=[0.8 + 0.25 * i for i in range(16)],
            tonnes=[4.0] * 16,
            imp_max=0.022,
            imp_fracs=[
                0.004, 0.012, 0.005, 0.018, 0.009, 0.025, 0.014, 0.031,
                0.019, 0.038, 0.022, 0.044, 0.028, 0.052, 0.035, 0.060,
            ],
            energy_budget=620.0,
            energy_per_t=[
                10.0, 14.0, 18.0, 12.0, 22.0, 15.0, 25.0, 17.0,
                28.0, 19.0, 30.0, 21.0, 33.0, 24.0, 36.0, 27.0,
            ],
        )
    )

    # 4. Carlin Goldstrike Roaster Table 13-7 refractory 4-parcel blend
    cases.append(solve_carlin_goldstrike_roaster_case())

    # 5. Pueblo Viejo E265 dynamic Direct POX vs Float+POX split LP
    cases.append(solve_pueblo_viejo_pox_split_case())

    # 6-8. Multi-period dense intra-bin stockpile: K=1 (fails 1%), K=4 (passes), K=8 (tighter)
    dp = dense_periods()
    for k in (1, 4, 8):
        cases.append(
            solve_stockpile_pair_highs(
                name=f"stockpile_dense_k{k}",
                periods=dp,
                bins=make_uniform_bins(1.0, 5.0, k),
                total_cap=180.0,
            )
        )

    # 9-10. Opening stock + partial reclaim (4 bins and 8 bins)
    for k in (4, 8):
        op_periods, op_bins = opening_partial_periods(k)
        cases.append(
            solve_stockpile_pair_highs(
                name=f"stockpile_opening_partial_k{k}",
                periods=op_periods,
                bins=op_bins,
                total_cap=150.0,
            )
        )

    payload = {
        "schema": "fmine.gate_push_blend_highs.v1",
        "oracle": f"scipy {scipy.__version__} linprog(method='highs')",
        "generator": "scripts/oracle/gate_push_blend_highs.py",
        "tolerance": 1e-7,
        "mccormick_gap_threshold": 0.01,
        "cases": cases,
    }
    raw = json.dumps(payload, indent=2, sort_keys=False) + "\n"
    out_path = Path("fixtures/fmine-optimize/gate_push_blend_highs.json")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(raw, encoding="utf-8")
    digest = hashlib.sha256(raw.encode("utf-8")).hexdigest()
    print(f"Wrote {out_path} ({len(cases)} cases, sha256={digest})")
    for c in cases:
        if c["kind"] == "stockpile_binned_vs_mccormick":
            print(
                f"  {c['name']}: binned_lp={c['binned_lp_objective']:.6f} "
                f"replay={c['binned_exact_replay_objective']:.6f} "
                f"mccormick={c['mccormick_upper_bound']:.6f} "
                f"rel_gap={c['relative_gap']*100:.4f}% gate={c['meets_one_percent_gate']}"
            )
        else:
            print(f"  {c['name']}: obj={c['objective']:.6f}")


if __name__ == "__main__":
    main()
