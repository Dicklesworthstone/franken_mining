"""Stress the cash flows of a successfully replayed pre-tax developer study (bd-gqu3.8)."""

import argparse
import hashlib
import json
import math
import os
import re
import subprocess
from fractions import Fraction
from pathlib import Path


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def replay(args):
    worksheet = sha256(args.worksheet)
    command = [args.fmine, "check", "developer-npv", str(args.worksheet), "--json"]
    run = subprocess.run(command, stdout=subprocess.PIPE, timeout=120)
    try:
        env = json.loads(run.stdout)
    except (json.JSONDecodeError, UnicodeDecodeError) as error:
        raise ValueError("invalid developer replay response") from error
    if (run.returncode or env["status"] != "ok" or env["refusal"] is not None):
        raise ValueError(f"native replay refused · {env.get('refusal')}")
    authority = {"execution_authorized", "geotechnical_signoff", "regulatory_compliance_claim",
                 "reserve_disclosure_claim"}
    if (env["exit_code"] != 0 or env["schema_version"] != "fmine.env.v1"
            or env["verb"] != "check developer-npv" or env["flags"].keys() != authority
            or any(v is not False for v in env["flags"].values())):
        raise ValueError("unexpected command or authority")
    p = env["payload"]
    if (p["schema"] != "fmine.developer-npv.v1" or p["worksheet"]["sha256"] != worksheet
            or p["evidence"] != "declared_public" or p["tax_basis"] != "pre_tax"
            or p["compatible_convention"] != "EndYear"):
        raise ValueError("expected a matching public pre-tax end-year replay")
    if sha256(args.report) != p["source_document"]["declared_sha256"]:
        raise ValueError("PDF SHA-256 does not match the declared report")
    match, = (x for x in p["comparisons"] if x["overlaps_printed"] is True)
    timing = p["year_zero_timing"]
    if match["convention"] != "EndYear" or match.get("year_zero_timing", timing) != timing:
        raise ValueError("inconsistent convention")
    return p, worksheet, [Fraction(x) for x in match["npv_bounds_usd_m"]]


def build(args):
    p, worksheet, original = replay(args)
    offset = {"valuation_date": 0, "end_of_first_period": 1}[p["year_zero_timing"]]
    rate = Fraction(p["discount_rate"])
    half = Fraction(p["flow_step_usd_m"]) / 2
    flows = [Fraction(row["cash_flow_usd_m"]) for row in p["flows"]]
    if (rate <= 0 or half < 0 or len(flows) < 2 or flows[0] + half >= 0
            or any(row["year"] != i or not row["locator"] for i, row in enumerate(p["flows"]))):
        raise ValueError("need a positive rate, initial outlay and consecutive cited cash flows")
    q = 1 / (1 + rate)
    # Keep initial funding fixed. Shift the entire later schedule including terminal losses.
    initial = [(flows[0] + h) * q**offset for h in (-half, half)]
    tail = [sum((v + h) * q**(year + offset) for year, v in enumerate(flows[1:], 1))
            for h in (-half, half)]
    if tail[0] <= 0:
        raise ValueError("remaining cash flows must have positive present value throughout")
    rows = []
    carry = Fraction(0)
    for delay in range(11):
        if delay:
            carry += q**(offset + delay)
        bounds = [first + later * q**delay for first, later in zip(initial, tail)]
        if delay == 0 and bounds != original:
            raise ValueError("baseline does not reproduce native rounding bounds")
        # One exact common denominator per row lets the browser use integer dollars.
        values = [*bounds, q**offset, carry]
        den = math.lcm(*(v.denominator for v in values))
        rows.append([str(den), *(str(int(v * den)) for v in values)])
    return dict(document=p["document"], source=p["source_document"], worksheet=worksheet,
                published=p["printed_npv_usd_m"], npv_at=p["npv_locator"], rate=str(rate * 100),
                rate_at=p["rate_locator"], step=str(2 * half), offset=offset, rows=rows,
                flows=[[f["cash_flow_usd_m"], f["locator"]] for f in p["flows"]],
                assumptions=[args.price, args.overrun, args.carry, args.delay])


def amount(text):
    if not re.fullmatch(r"[0-9]{1,9}(?:\.[0-9]{1,6})?", text):
        raise argparse.ArgumentTypeError("enter nonnegative USD millions with at most six decimals")
    return text


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("worksheet", type=Path)
    cli.add_argument("--report", required=True, type=Path, help="original PDF identified by the worksheet")
    cli.add_argument("--fmine", default=os.environ.get("FMINE_BIN", "fmine"))
    cli.add_argument("--out", required=True, type=Path)
    cli.add_argument("--delay", type=int, choices=range(11), default=0)
    for key in ("price", "overrun", "carry"):
        cli.add_argument("--" + key, type=amount, default="0", help="scenario assumption in USD millions")
    args = cli.parse_args()
    try:
        data = json.dumps(build(args), sort_keys=True, separators=(",", ":"), allow_nan=False)
        template = Path(__file__).with_suffix(".html").read_text(encoding="utf-8")
        page = template.replace("<!--DATA-->", data.replace("<", r"\u003c")).encode("utf-8")
        with args.out.open("xb") as output:
            output.write(page)
        print(json.dumps({"sha256": hashlib.sha256(page).hexdigest()}))
    except (ValueError, KeyError, TypeError, AttributeError, ArithmeticError, OSError, subprocess.SubprocessError) as error:
        cli.exit(1, f"value at delay failed · {error}\n")


if __name__ == "__main__":
    main()
