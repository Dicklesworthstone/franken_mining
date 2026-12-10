#!/usr/bin/env python3
"""Independent lab-lane exact-rational drillhole compositing oracle for GATE-STRATA-G1 (BD-238).

Shares ZERO code with Rust crates. Computes exact drillhole composite intervals using
Python's `fractions.Fraction` across eight multi-domain scenarios covering:
  - domain-boundary splitting & sample splitting across contacts
  - all four residual rules (Keep, MergeBelow, DropBelow, Distribute)
  - length-weighted and mass-weighted (variable density) intensive grades
  - unsampled core gaps (null composite value, never zero grade)
  - censored assay bounds [lo, hi] (below detection & above upper limit, G-CENS)
  - extensive additive quantities (contained metal conservation)

Writes `fixtures/fmine-drill/composite_intervals.json` for verification by
`crates/fmine-drill/tests/composite_oracle.rs`.

Usage:
  python3 -I scripts/oracle/drill_composite_oracle.py
"""

from __future__ import annotations

import hashlib
import json
import sys
from fractions import Fraction
from pathlib import Path
from typing import Any


def q(v: str | int) -> Fraction:
    return Fraction(v)


def cut_pieces(from_mm: int, to_mm: int, length_mm: int, residual: dict[str, Any]) -> list[tuple[int, int, bool]]:
    length = to_mm - from_mm
    kind = residual["kind"]
    if kind == "Distribute":
        n = max(1, (length + length_mm // 2) // length_mm)

        def cut(i: int) -> int:
            return from_mm + (i * length + n // 2) // n

        return [(cut(i), cut(i + 1), False) for i in range(n)]

    whole = length // length_mm
    rest = length % length_mm
    out: list[tuple[int, int, bool]] = [
        (from_mm + i * length_mm, from_mm + (i + 1) * length_mm, False) for i in range(whole)
    ]
    if rest > 0:
        tail = (from_mm + whole * length_mm, to_mm)
        if kind == "MergeBelow" and rest < residual["min_mm"]:
            if out:
                prev_from, _, _ = out[-1]
                out[-1] = (prev_from, to_mm, False)
            else:
                out.append((tail[0], tail[1], False))
        elif kind == "DropBelow" and rest < residual["min_mm"]:
            out.append((tail[0], tail[1], True))
        else:
            out.append((tail[0], tail[1], False))
    return out


def composite_exact(case: dict[str, Any]) -> dict[str, Any]:
    """Compute exact rational composites and conservation totals for one drillhole case."""
    domains = sorted(case["domains"], key=lambda d: (d["from_mm"], d["to_mm"]))
    inputs = case["inputs"]
    rule = case["rule"]
    length_mm = rule["length_mm"]
    weighting = rule["weighting"]
    additivity = rule["additivity"]
    residual = rule["residual"]

    composites: list[dict[str, Any]] = []
    dropped: list[dict[str, Any]] = []

    comp_sum_lo = Fraction(0)
    comp_sum_hi = Fraction(0)

    for dom in domains:
        for c_from, c_to, is_dropped in cut_pieces(dom["from_mm"], dom["to_mm"], length_mm, residual):
            sampled_mm = 0
            w_tot = Fraction(0)
            sum_lo = Fraction(0)
            sum_hi = Fraction(0)
            used_idx: list[int] = []

            for idx, inp in enumerate(inputs):
                ov_from = max(c_from, inp["from_mm"])
                ov_to = min(c_to, inp["to_mm"])
                if ov_from >= ov_to:
                    continue
                shared = ov_to - ov_from
                inp_len = inp["to_mm"] - inp["from_mm"]
                frac = Fraction(shared, inp_len)
                lo = q(inp["lo"])
                hi = q(inp["hi"])

                used_idx.append(idx)
                sampled_mm += shared
                if additivity == "IntensiveWeighted":
                    if weighting == "Length":
                        w = Fraction(shared)
                    else:
                        w = q(inp["mass_kg"]) * frac
                    w_tot += w
                    sum_lo += w * lo
                    sum_hi += w * hi
                else:
                    w_tot += Fraction(shared)
                    sum_lo += lo * frac
                    sum_hi += hi * frac

            if sampled_mm == 0:
                val_lo = None
                val_hi = None
            elif additivity == "IntensiveWeighted":
                val_lo = float(sum_lo / w_tot)
                val_hi = float(sum_hi / w_tot)
                comp_sum_lo += sum_lo
                comp_sum_hi += sum_hi
            else:
                val_lo = float(sum_lo)
                val_hi = float(sum_hi)
                comp_sum_lo += sum_lo
                comp_sum_hi += sum_hi

            rec = {
                "domain": dom["code"],
                "from_mm": c_from,
                "to_mm": c_to,
                "sampled_mm": sampled_mm,
                "weight": float(w_tot),
                "lo": val_lo,
                "hi": val_hi,
                "inputs": used_idx,
            }
            (dropped if is_dropped else composites).append(rec)

    # Independent input-to-domain conservation check in exact Fractions
    in_sum_lo = Fraction(0)
    in_sum_hi = Fraction(0)
    for dom in domains:
        for inp in inputs:
            ov_from = max(dom["from_mm"], inp["from_mm"])
            ov_to = min(dom["to_mm"], inp["to_mm"])
            if ov_from >= ov_to:
                continue
            shared = ov_to - ov_from
            inp_len = inp["to_mm"] - inp["from_mm"]
            frac = Fraction(shared, inp_len)
            lo = q(inp["lo"])
            hi = q(inp["hi"])
            if additivity == "IntensiveWeighted":
                w = Fraction(shared) if weighting == "Length" else q(inp["mass_kg"]) * frac
                in_sum_lo += w * lo
                in_sum_hi += w * hi
            else:
                in_sum_lo += lo * frac
                in_sum_hi += hi * frac

    assert in_sum_lo == comp_sum_lo and in_sum_hi == comp_sum_hi, (
        f"exact conservation mismatch in {case['name']}"
    )

    return {
        "name": case["name"],
        "rule": rule,
        "domains": domains,
        "inputs": inputs,
        "composites": composites,
        "dropped": dropped,
        "conservation_inputs_lo": float(in_sum_lo),
        "conservation_inputs_hi": float(in_sum_hi),
    }


def build_cases() -> list[dict[str, Any]]:
    return [
        {
            "name": "bench_length_keep_multi_domain",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "Keep"},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "OX", "from_mm": 0, "to_mm": 5000},
                {"code": "TR", "from_mm": 5000, "to_mm": 9500},
                {"code": "FR", "from_mm": 9500, "to_mm": 14000},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 1200, "lo": "1.25", "hi": "1.25", "mass_kg": None},
                {"from_mm": 1200, "to_mm": 2700, "lo": "2.40", "hi": "2.40", "mass_kg": None},
                {"from_mm": 2700, "to_mm": 4300, "lo": "0.85", "hi": "0.85", "mass_kg": None},
                {"from_mm": 4300, "to_mm": 6100, "lo": "3.60", "hi": "3.60", "mass_kg": None},
                {"from_mm": 6100, "to_mm": 8000, "lo": "5.10", "hi": "5.10", "mass_kg": None},
                {"from_mm": 8000, "to_mm": 10200, "lo": "2.95", "hi": "2.95", "mass_kg": None},
                {"from_mm": 10200, "to_mm": 12500, "lo": "7.20", "hi": "7.20", "mass_kg": None},
                {"from_mm": 12500, "to_mm": 14000, "lo": "4.05", "hi": "4.05", "mass_kg": None},
            ],
        },
        {
            "name": "residual_merge_below_boundary",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "MergeBelow", "min_mm": 1000},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "SHORT_MERGE", "from_mm": 0, "to_mm": 4800},
                {"code": "EXACT_KEEP", "from_mm": 4800, "to_mm": 9800},
                {"code": "TINY_SOLE", "from_mm": 9800, "to_mm": 10500},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 3000, "lo": "1.50", "hi": "1.50", "mass_kg": None},
                {"from_mm": 3000, "to_mm": 6500, "lo": "4.20", "hi": "4.20", "mass_kg": None},
                {"from_mm": 6500, "to_mm": 10500, "lo": "2.80", "hi": "2.80", "mass_kg": None},
            ],
        },
        {
            "name": "residual_drop_below_and_conservation",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "DropBelow", "min_mm": 1200},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "HG", "from_mm": 1000, "to_mm": 6100},
                {"code": "LG", "from_mm": 6100, "to_mm": 11300},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 3500, "lo": "6.30", "hi": "6.30", "mass_kg": None},
                {"from_mm": 3500, "to_mm": 7500, "lo": "2.15", "hi": "2.15", "mass_kg": None},
                {"from_mm": 7500, "to_mm": 12000, "lo": "0.95", "hi": "0.95", "mass_kg": None},
            ],
        },
        {
            "name": "residual_distribute_equal_cuts",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "Distribute"},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "D1", "from_mm": 0, "to_mm": 5000},
                {"code": "D2", "from_mm": 5000, "to_mm": 12300},
                {"code": "D3", "from_mm": 12300, "to_mm": 13300},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 2500, "lo": "3.10", "hi": "3.10", "mass_kg": None},
                {"from_mm": 2500, "to_mm": 7000, "lo": "1.75", "hi": "1.75", "mass_kg": None},
                {"from_mm": 7000, "to_mm": 11000, "lo": "4.65", "hi": "4.65", "mass_kg": None},
                {"from_mm": 11000, "to_mm": 13300, "lo": "2.25", "hi": "2.25", "mass_kg": None},
            ],
        },
        {
            "name": "mass_weighted_variable_density",
            "rule": {
                "length_mm": 2000,
                "weighting": "Mass",
                "residual": {"kind": "Keep"},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "SULF", "from_mm": 0, "to_mm": 4500},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 1000, "lo": "1.00", "hi": "1.00", "mass_kg": "2.4"},
                {"from_mm": 1000, "to_mm": 2500, "lo": "6.00", "hi": "6.00", "mass_kg": "6.15"},
                {"from_mm": 2500, "to_mm": 4500, "lo": "2.50", "hi": "2.50", "mass_kg": "5.2"},
            ],
        },
        {
            "name": "unsampled_gaps_and_empty_composite",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "Keep"},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "VEIN", "from_mm": 0, "to_mm": 8000},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 1500, "lo": "4.50", "hi": "4.50", "mass_kg": None},
                {"from_mm": 4500, "to_mm": 6500, "lo": "8.20", "hi": "8.20", "mass_kg": None},
            ],
        },
        {
            "name": "censored_below_detection_and_above_upper",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "Keep"},
                "additivity": "IntensiveWeighted",
            },
            "domains": [
                {"code": "CENS", "from_mm": 0, "to_mm": 4000},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 1000, "lo": "0", "hi": "0.000005", "mass_kg": None},
                {"from_mm": 1000, "to_mm": 2500, "lo": "0.00002", "hi": "0.00002", "mass_kg": None},
                {"from_mm": 2500, "to_mm": 4000, "lo": "0.005", "hi": "1", "mass_kg": None},
            ],
        },
        {
            "name": "extensive_additive_contained_metal",
            "rule": {
                "length_mm": 2000,
                "weighting": "Length",
                "residual": {"kind": "Keep"},
                "additivity": "ExtensiveAdditive",
            },
            "domains": [
                {"code": "EXT_A", "from_mm": 0, "to_mm": 3000},
                {"code": "EXT_B", "from_mm": 3000, "to_mm": 6000},
            ],
            "inputs": [
                {"from_mm": 0, "to_mm": 2400, "lo": "12.0", "hi": "12.0", "mass_kg": None},
                {"from_mm": 2400, "to_mm": 4800, "lo": "18.0", "hi": "18.0", "mass_kg": None},
                {"from_mm": 4800, "to_mm": 6000, "lo": "9.0", "hi": "9.0", "mass_kg": None},
            ],
        },
    ]


def main() -> None:
    results = [composite_exact(c) for c in build_cases()]
    payload = {
        "schema": "fmine.drill_composite_oracle.v1",
        "oracle": f"Python {sys.version.split()[0]} exact fractions.Fraction downhole compositor",
        "generator": "scripts/oracle/drill_composite_oracle.py",
        "cases": results,
    }
    raw = json.dumps(payload, indent=2) + "\n"
    out_path = Path("fixtures/fmine-drill/composite_intervals.json")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(raw, encoding="utf-8")
    digest = hashlib.sha256(raw.encode("utf-8")).hexdigest()
    total_c = sum(len(r["composites"]) for r in results)
    total_d = sum(len(r["dropped"]) for r in results)
    print(f"Wrote {out_path} ({len(results)} cases, {total_c} composites, {total_d} dropped, sha256={digest})")


if __name__ == "__main__":
    main()
