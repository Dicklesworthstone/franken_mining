"""Review one site or compare cost pressure across sites from dated public fmine commands."""

import argparse
import hashlib
import json
import os
import re
import subprocess
from datetime import date
from fractions import Fraction
from pathlib import Path


class Refused(ValueError):
    """A native refusal is a missing comparison, never a zero observation."""

    def __init__(self, code, what):
        self.code = code
        super().__init__(f"{code} · {what}")


def read(args, cutoff, through=None, *, site=None):
    site = site or args.site
    command = ["guidance", "completion"] if through else ["track-record"]
    extra = ["--through", through, "--metric", args.metric] if through else []
    run = subprocess.run([args.fmine, *command, "--workspace", str(args.workspace), "--issuer", "barrick",
                          "--site", site, "--as-of", cutoff, *extra, "--json"],
                         stdout=subprocess.PIPE, timeout=120)
    try:
        envelope = json.loads(run.stdout)
    except (json.JSONDecodeError, UnicodeDecodeError) as error:
        raise ValueError(f"invalid fmine response for {site} at {cutoff}") from error
    authority = {"reserve_disclosure_claim", "execution_authorized", "geotechnical_signoff",
                 "regulatory_compliance_claim"}
    flags = envelope["flags"]
    if (envelope["verb"] != " ".join(command) or envelope["schema_version"] != "fmine.env.v1"
            or run.returncode != envelope["exit_code"] or not isinstance(flags, dict) or flags.keys() != authority
            or any(v is not False for v in flags.values())):
        raise ValueError("unexpected command response or authority flags")
    if run.returncode and envelope["status"] == "refused":
        refusal = envelope["refusal"]
        raise Refused(refusal["code"], refusal["what"])
    if run.returncode or envelope["status"] != "ok" or envelope["refusal"] is not None:
        raise ValueError(f"{envelope['verb']} failed")
    p = envelope["payload"]
    if (p["lane"] != "public" or p["issuer"] != "barrick" or p["as_of"] != cutoff
            or p["workbooks_available_by"] > cutoff or not re.fullmatch("[a-f0-9]{64}", p["digest"])):
        raise ValueError("expected a dated Barrick public report at the requested cutoff")
    if through:
        version = {"aisc": 1, "c1": 2, "tcc": 3}[args.metric]
        if (p["schema"] != f"fmine.guidance.completion.v{version}" or p["site"] != site
                or p["through"] != through or p["guidance_published_at"] > cutoff):
            raise ValueError("wrong completion scope or later guidance")
        # DESIGN. The native command also supports retrospective combinations.
        # Every row in this review describes the decision at the workbook release.
        if p["guidance_published_at"] > p["workbooks_available_by"]:
            raise ValueError(f"guidance postdates {through} results, retry with --as-of {p['workbooks_available_by']}")
    elif p["schema"] != "fmine.guidance.track-record.as-of.v1":
        raise ValueError("expected a dated original-outcome comparison")
    return p


def location(anchor):
    file, at = Path(anchor["file"]).name, anchor["locator"]
    return at if at.startswith(file + ":") else file + ":" + at


def bounds(claim):
    interval = claim["interval"]
    lo, hi = Fraction(interval["lo"]), Fraction(interval["hi"])
    if interval["closed"] is not True or lo > hi:
        raise ValueError("invalid published bounds")
    return lo, hi


def supply(p, cost):
    """Preserve the scored requirements. Independently invert the upper endpoint for a sales sensitivity."""
    inputs, needs = p["inputs"], p["requirements"]
    basis = inputs["production_guidance"]["ownership_basis"]
    subject = inputs["production_guidance"]["subject"]
    if basis != {"kind": "100_percent"} and not (
            basis["kind"] == "attributable" and 0 < Fraction(basis["share"]) <= 1):
        raise ValueError("expected an explicit ownership basis")
    month = int(p["through"][-1]) * 3
    gold = inputs["ytd_production"]["kind"] == "production_koz"
    production, sales, unit, scale = ("koz", "koz", "oz", 1000) if gold else ("kt", "million_lb", "lb", 1)
    for name, kind in (("production_guidance", f"production_{production}"), ("ytd_production", f"production_{production}"),
                       ("remaining_sold", f"sold_{sales}"), ("ytd_sold", f"sold_{sales}"),
                       (f"{cost}_guidance", f"{cost}_usd_per_sold_{unit}"), (f"ytd_{cost}", f"{cost}_usd_per_sold_{unit}")):
        claim = inputs[name]
        months = (1, month) if name.startswith("ytd_") else (month + 1, 12) if name == "remaining_sold" else (1, 12)
        if (claim["subject"] != subject or claim["ownership_basis"] != basis or claim["kind"] != kind
                or claim["year"] != int(p["through"][:4]) or (claim["first_month"], claim["last_month"]) != months
                or not claim["anchors"] or any(not re.fullmatch(r"[a-f0-9]{64}", anchor["sha256"])
                                               or not anchor["file"] or not anchor["locator"]
                                               for anchor in claim["anchors"])):
            raise ValueError(f"inconsistent site, period, basis, units or sources for {name}")
    ytd, rate = bounds(inputs["ytd_sold"]), bounds(inputs[f"ytd_{cost}"])
    target = bounds(inputs[f"{cost}_guidance"])
    sold = bounds(inputs["remaining_sold"])
    if min(*sold, *ytd) <= 0:
        raise ValueError("positive sold volumes are required")
    # DESIGN. At annual rate H, remaining spend = H × S + (H − R) × Y,
    # in thousand USD for gold, million USD for copper. Keep the repeated Y coupled.
    offsets = [(target[1] - r) * y for r in rate for y in ytd]
    caps = [(target[1] * s + d) / scale for s in sold for d in offsets]
    rates = [target[1] + d / s for s in sold for d in offsets]
    high, = (row for row in p["frontier"] if bounds(row[f"annual_{cost}"]) == (target[1], target[1]))
    if (bounds(high[f"remaining_{cost}_spend"]) != (min(caps), max(caps))
            or bounds(high[f"remaining_{cost}_rate"]) != (min(rates), max(rates))):
        raise ValueError("sales sensitivity disagrees with the native upper endpoint")
    printed = {}
    for name in ("ytd_production", "ytd_sold", f"ytd_{cost}"):
        at = {(location(a), a["sha256"]) for a in inputs[name]["anchors"]}
        matches = [s for s in p["source_claims"] if (s["at"], s["sha256"]) in at]
        if len(matches) != 1:
            raise ValueError(f"expected one original with matching locator and SHA-256 for {name}")
        source = matches[0]
        if source["vintage"] != p["through"] or source["subject"] != subject or not source["value"]["displayed"]:
            raise ValueError(f"missing or inconsistent printed original for {name}")
        printed[name] = source["value"]["displayed"]
    return dict(through=p["through"], cutoff=p["as_of"], published=p["guidance_published_at"],
                site=subject, basis=basis, production=production, sales=sales, unit=unit, scale=scale, printed=printed,
                target=target, produced=bounds(inputs["ytd_production"]), sold=ytd, rate=rate,
                goal=bounds(inputs["production_guidance"]), required=bounds(needs["remaining_production"]),
                scenario=sold, spend=bounds(needs[f"remaining_{cost}_spend"]), cap=[min(caps), max(caps)],
                zero_spend=[-max(offsets) / target[1], -min(offsets) / target[1]]
                if target[1] > 0 and max(offsets) < 0 else None,
                required_rate=bounds(needs[f"remaining_{cost}_rate"]), offsets=[min(offsets), max(offsets)],
                tier=p["envelope_tier"], verdict=p["verdict"], digest=p["digest"])


def prior_results(p, site, year, metrics):
    """Keep missing originals visible. A later comparative cannot fill their place."""
    rows = []
    for row in p["rows"]:
        if row["year"] >= year or row["metric"] not in metrics or not row["earliest_registered"]:
            continue
        g, first = row["guidance"], row["first_published"]
        if row["site"] != site or g["period"] != f"{row['year']}FY" or g["published_at"] > p["as_of"]:
            raise ValueError("track record crosses site, year or cutoff")
        item = dict(year=row["year"], metric=row["metric"], guidance=g["token"], basis=g["basis"],
                    issued=g["published_at"], source=g["at"], sha=g["sha256"], status=first["status"])
        score = first["score"]
        if row["ambiguous_earliest"]:
            item["status"] = "ambiguous earliest guidance"
        elif score:
            original, = (s for s in first["sources"] if s["at"] in score["inputs"])
            if (original["vintage"] != f"{row['year']}Q4" or original["period"] != f"{row['year']}FY"
                    or original["unit"] != g["unit"] or first["status"] != "original_annual_release"):
                raise ValueError("expected an original annual result in the same units")
            item.update(actual=original["value"]["displayed"], at=original["at"], hash=original["sha256"],
                        side=score["side"], boundary=score["boundary"],
                        uncertain=score["possibly_inside"] and not score["definitely_inside"])
        rows.append(item)
    return sorted(rows, key=lambda r: (r["year"], r["metric"]))


def build(args):
    cutoff, cost = args.as_of.isoformat(), args.metric
    current = read(args, cutoff, args.through)
    view = supply(current, cost)
    year, quarter = args.through.split("Q")
    track = read(args, cutoff)
    rate = f"{cost}_usd_per_{view['unit']}"
    production = "production_" + view["production"]
    prior = prior_results(track, args.site, int(year), (production, rate))

    # DESIGN. Earlier worksheets use their own release dates. Never re-run a
    # first-half decision using the third-quarter guidance or a later outcome.
    available = {r["file"]: r for r in current["source_availability"] if r["eligible"]}
    timeline, evidence = [], {}

    printed = {}

    def cite(label, claims, originals):
        for s in originals:
            printed[s["at"], s["sha256"]] = [s["value"]["displayed"], s["unit"]]
        for claim in claims:
            for a in claim["anchors"]:
                evidence.setdefault((location(a), a["sha256"]), set()).add(label)

    for q in range(1, int(quarter) + 1):
        period = f"{year}Q{q}"
        report, snapshot = current, view
        if period != args.through:
            release = available.get(f"Barrick_Q{q}_{year}_Mine_Stats.xlsx")
            if not release or release["basis_kind"] != "registered_publication" or release["available_by"] > cutoff:
                timeline.append(dict(through=period, missing="No eligible dated workbook"))
                continue
            try:
                report = read(args, release["available_by"], period)
            except Refused as error:
                timeline.append(dict(through=period, missing=str(error)))
                continue
            snapshot = supply(report, cost)
            if any(snapshot[k] != view[k] for k in ("basis", "site", "production", "unit")):
                timeline.append(dict(through=period, missing="Different ownership or unit basis"))
                continue
        cite(period, report["inputs"].values(), report["source_claims"])
        timeline.append(snapshot)

    history = current["history"]
    originals = {s["id"]: s["source_claims"] for s in history["sources"]}
    checks = []
    for check in history["checks"]:
        t, w = check["totals"], check["witness"]
        cite(check["id"], [t], originals[check["id"]])
        item = dict(period=check["id"], seasonal=check["same_season"], production=t[production],
                    sales=t["sold_" + view["sales"]], rate=t[rate], volume_ok=check["production_possible"],
                    cost_ok=check["cost_possible"], unknown=check["indeterminate"])
        if w is not None:
            if w["independently_checked"] is not True:
                raise ValueError("unchecked historical comparison")
            item["match"] = [w["completion"]["annual_" + production], w["completion"]["annual_" + rate]]
        checks.append(item)
    if checks:
        best = max(checks, key=lambda w: Fraction(w["production"]["hi"]))
        gap = view["required"][0] - Fraction(best["production"]["hi"])
        if gap > 0:
            view["gap"] = dict(minimum=gap, period=best["period"], production=best["production"])
    tech = current["technical"]
    if tech["tier"] == "T2":
        cite("Technical scenario", [tech["maximum_production"]], [])
    return dict(current=view, timeline=timeline, cost=cost.upper(), history=checks, exclusions=history["exclusions"],
                prior=prior, track_digest=track["digest"], technical=tech, warnings=current["warnings"],
                assumption=current["sales_scenario"], availability=current["availability_basis"],
                sources=[(a, sha, sorted(uses), printed.get((a, sha))) for (a, sha), uses in evidence.items()])


def pressure_review(args, sites):
    """Rank the original sales scenarios. One site's shortfall never offsets another's."""
    rows, missing = [], []
    cutoff = args.as_of.isoformat()
    for site in sites:
        try:
            report = read(args, cutoff, args.through, site=site)
        except Refused as error:
            # Missing assertions and unusable cells stay visible. Never salvage a failed integrity check.
            if error.code not in ("FMINE-REF-201", "FMINE-REF-208"):
                raise
            missing.append(dict(site=site, reason=str(error)))
            continue
        row = supply(report, args.metric)
        # Same YTD rate R in both periods. Reusing R in the annual numerator is
        # essential: independent spend and allowance intervals lose that constraint.
        high = row["target"][1]
        pressure = [(r - high) * (y + s) / row["scale"]
                    for r in row["rate"] for y in row["sold"] for s in row["scenario"]]
        sources = {}
        for name, claim in report["inputs"].items():
            for anchor in claim["anchors"]:
                sources.setdefault((location(anchor), anchor["sha256"]), []).append(name)
        checks = report["history"]["checks"]
        witnesses = [check["witness"] for check in checks if check["witness"] is not None]
        if any(w["independently_checked"] is not True for w in witnesses):
            raise ValueError("unchecked historical comparison")
        row.update(key=site, pressure=[min(pressure), max(pressure)], matches=len(witnesses),
                   checked=len(checks), excluded=len(report["history"]["exclusions"]),
                   warnings=report["warnings"], assumption=report["sales_scenario"],
                   availability=report["availability_basis"],
                   sources=[(at, sha, sorted(uses)) for (at, sha), uses in sorted(sources.items())])
        rows.append(row)
    if not rows:
        raise ValueError("No comparable sites. " + " · ".join(m["site"] + " " + m["reason"] for m in missing))
    rows.sort(key=lambda r: (-r["pressure"][0], r["key"]))
    return dict(rows=rows, missing=missing, cutoff=cutoff, through=args.through, cost=args.metric.upper())


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--fmine", default=os.environ.get("FMINE_BIN", "fmine"))
    cli.add_argument("--workspace", type=Path, default=Path(__file__).resolve().parents[2])
    cli.add_argument("--site", required=True, action="append",
                     help="Repeat for a dated comparison of cost pressure across sites")
    cli.add_argument("--metric", choices=("aisc", "c1", "tcc"), required=True)
    cli.add_argument("--as-of", type=date.fromisoformat, required=True)
    cli.add_argument("--through", required=True)
    cli.add_argument("--out", type=Path, required=True)
    args = cli.parse_args()
    if not re.fullmatch(r"[0-9]{4}Q[1-3]", args.through):
        cli.error("--through must name an interim quarter such as 2026Q2")
    try:
        if args.out.exists():
            raise ValueError("choose a new output path")
        if len(args.site) == 1:
            args.site = args.site[0]
            data = build(args)
            template_name = "guidance.html"
        else:
            if len(set(args.site)) != len(args.site) or not all(
                    re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", s) for s in args.site):
                raise ValueError("use distinct lowercase site keys")
            data = pressure_review(args, args.site)
            template_name = "guidance_pressure.html"
        template = Path(__file__).with_name(template_name).read_text(encoding="utf-8")
        serialized = json.dumps(data, default=str, sort_keys=True, separators=(",", ":"), allow_nan=False)
        page = template.replace("<!--DATA-->", serialized.replace("<", r"\u003c")).encode()
        with args.out.open("xb") as output:
            output.write(page)
        digest = hashlib.sha256(page).hexdigest()
        if "current" in data:
            summary = dict(through=args.through, site=args.site, metric=args.metric,
                           sha256=digest, verdict=data["current"]["verdict"])
        else:
            summary = dict(through=args.through, metric=args.metric, sha256=digest,
                           included=[r["key"] for r in data["rows"]],
                           missing=[r["site"] for r in data["missing"]])
        print(json.dumps(summary))
    except (ValueError, KeyError, TypeError, ZeroDivisionError, OSError, subprocess.SubprocessError) as error:
        cli.exit(1, f"guidance review failed · {error}\n")


if __name__ == "__main__":
    main()
