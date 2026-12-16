# FACT: The input is the independent openpyxl read from mine_stats_extract3.py (W1).
# Usage: mine_stats_vintage_census.py PROFILE WORKBOOK_DIR EXTRACT [ASSURANCE] [--site-quarters PATH] [--site-checks PATH]
# EXTRACT must come from the same registered Mine Stats workbooks as ASSURANCE.
"""Check Mine Stats Claims, identities, first-to-later pairs and separate AISC scopes against the workbooks."""

import argparse
import hashlib
import io
import json
import math
import re
import sys
import tomllib
from collections import Counter, defaultdict
from decimal import Decimal, InvalidOperation, localcontext
from fractions import Fraction
from pathlib import Path

import census2
import fidelity
import mine_stats_census as mine
import region_census
import share_census
import xl
from claim_body_known_answers import blake3, crc32c, s
from formats import Unsupported, parse_format, read_displayed
from mine_stats_extract3 import detail_metal

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import register_vintage as vintage

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "repro/barrick"))
import waterfall_census as waterfall


def read_json(path, *, parse_float=float):
    try:
        return json.loads(path.read_text(encoding="utf-8"), parse_float=parse_float,
                          object_pairs_hook=vintage.unique_fields)
    except (OSError, ValueError) as error:
        raise SystemExit(f"{path}: {error}") from error


def same_json(a, b):
    # Python compares booleans equal to zero and one. Preserve JSON types in counts and certificates.
    return a == b and json.dumps(a, sort_keys=True, default=str) == json.dumps(b, sort_keys=True, default=str)


def release(row):
    return f"{row['fy']}Q{row['fq']}"


def locator(row):
    return f"Barrick_{row['file']}_Mine_Stats.xlsx:{row['sheet']}!{row['cell']}"


def active(row, quarter):
    return row["first"] <= quarter <= row.get("last", quarter)


def metric_label(row, aliases):
    metric = row["field"] or row["metric"]
    for alias in aliases:
        if alias["label"] == metric and active(alias, release(row)):
            return alias["reads_as"], alias["evidence"]
    return metric, None


def series_key(row, aliases):
    metric, _ = metric_label(row, aliases)
    section = (row["section"] or "").casefold()
    if section == "costs per ounce ($/oz)":
        # W1: this label gains a redundant unit when Pueblo Viejo moves sheets.
        section = "costs per ounce"
    return row["view"], row["period"], row["site"], section, metric.casefold()


def period_bounds(period):
    year, suffix = period[:4], period[4:]
    if suffix in ("H1", "9M", "FY"):
        return year + "Q1", year + {"H1": "Q2", "9M": "Q3", "FY": "Q4"}[suffix]
    return period, period


def status_record(row, statuses):
    first, last = period_bounds(row["period"])
    month = {"Q1": "01", "Q2": "04", "Q3": "07", "Q4": "10"}[first[4:]]
    start_day = f"{first[:4]}-{month}-01"
    for status in statuses:
        if status["subject"] != row["site"]:
            continue
        if status["status"] == "disposed":
            if start_day > status["closed"]:
                return status
        elif active(status, first) and active(status, last):
            return status
    return {}


def numeric_status(record):
    if record.get("status") in ("withheld", "disposed"):
        return record["status"]
    return None


def assertion_value(row, displayed, statuses):
    raw = row["value"]
    if raw is None:
        return "blank", None
    if isinstance(raw, str):
        return ("nil" if raw.strip() == "—" else raw.strip()), raw
    if raw == 0 and numeric_status(status_record(row, statuses)):
        return "nil", str(raw)
    kind, text = displayed[locator(row)]
    if kind == "token" and raw == 0 and text.strip() in ("-", "–", "—"):
        return "number", Decimal(0)
    if kind != "shown":
        return "display_refused", None
    if text.endswith("%"):
        return "number", Decimal(text[:-1]).scaleb(-2)
    return "number", Decimal(text)


def disposition(first, later, values, members, corrections):
    for row in (first, later):
        if "_prod_100_" not in (row["field"] or "") and any(
            f"({share}%)" in row["site_raw"] for share in corrections[row["site"]]
        ):
            return "iii", None, "registered_basis_correction", False
        kind, _ = values[locator(row)]
        if kind == "display_refused":
            return None, "display_refused", "display_refused", False
    site = first["site"]
    if site in members and members[site][release(first)] != members[site][release(later)]:
        return None, "region_map", "region_map", False
    a, b = values[locator(first)], values[locator(later)]
    if a[0] == b[0] == "number":
        return ("i", None, None, False) if a == b else ("ii", None, "value", False)
    if a[0] != b[0]:
        return None, "non_numeric_comparison", "token", False
    return None, "non_numeric_comparison", None, a != b


def region_members(profile, region, quarter):
    return {r["member"] for r in profile.get("region_member", [])
            if r["region"] == region and active(r, quarter)}


def map_version(profile, region, vintage):
    members = region_members(profile, region, vintage)
    if not members:
        return f"unregistered:{vintage}"
    # DESIGN (bd-272.8). RMAP v1 binds the sorted distinct membership at publication.
    frame = b"FMNERMAP\x01\x00" + b"".join(s(name) for name in sorted(members))
    return blake3(frame + crc32c(frame).to_bytes(4, "little")).hex()


def expected_pairs(rows, profile, displayed):
    groups = defaultdict(dict)
    for row in rows:
        key = series_key(row, profile.get("mine_stats_label_alias", []))
        group = groups[key]
        if release(row) in group:
            raise ValueError(f"ambiguous oracle series {key} in {release(row)}")
        group[release(row)] = row
    regions = (r["name"] for r in profile["subject"] if r.get("kind") == "region")
    quarters = {release(row) for row in rows}
    members = {
        region: {q: region_members(profile, region, q) for q in quarters}
        for region in regions
    }
    corrections = defaultdict(set)
    for row in profile.get("printed_share_correction", []):
        corrections[row["subject"]].add(row["printed"])
    values = {
        locator(row): assertion_value(row, displayed, profile["subject_status"])
        for row in rows
    }
    pairs = {}
    for group in groups.values():
        first, *later = (group[q] for q in sorted(group))
        for row in later:
            pair = locator(first), locator(row)
            if pair in pairs:
                raise ValueError(f"duplicate oracle pairing {pair}")
            pairs[pair] = disposition(first, row, values, members, corrections)
    return pairs


def receipt_pairs(ledger, sources, claims):
    pairs = {}
    for entry in ledger["entries"]:
        first, = entry["first"]
        later, = entry["current"]
        for ref in (first, later):
            source = sources.get(ref["at"].split(":", 1)[0])
            cell = claims.get(ref["at"])
            if (source != (ref["sha256"], ref["release"]) or not cell
                    or not ref.get("claim_id") or ref["claim_id"] != cell["claim_id"]):
                raise ValueError(f"invalid citation {ref}")
            if (entry["subject"], entry["period"]) != (cell["subject"], cell["period"]):
                raise ValueError(f"incorrect vintage subject or period for {ref['at']}")
        # The later Claim carries the current line spelling after a label migration.
        if entry["metric"] != claims[later["at"]]["line"]:
            raise ValueError(f"incorrect vintage metric for {later['at']}")
        pair = first["at"], later["at"]
        if pair in pairs:
            raise ValueError(f"duplicate receipt pair {pair}")
        state, exclusion = entry["state"], entry["exclusion"]
        comparison = entry["comparison"]
        reason = comparison["reason"]
        changed = ("value", "token")
        comparison_states = {
            None: "unchanged",
            "display_refused": "not_comparable",
            "region_map": "not_comparable",
            "registered_basis_correction": "conflict",
        }
        comparison_state = "restated_silent" if reason in changed else comparison_states[reason]
        if comparison["state"] != comparison_state:
            raise ValueError(f"inconsistent comparison reason and state for {pair}")
        if not isinstance(comparison["token_glyph_changed"], bool):
            raise TypeError(f"invalid token change flag for {pair}")
        if state == "ii" and (entry["explanation"] != "reconstructed" or entry["disclosed"] is not False):
            raise ValueError(f"unexpected disclosure state for {pair}")
        if exclusion == "region_map" and not any(
            note["evidence"] == "E461" for note in comparison["disclosures"]
        ):
            raise ValueError(f"missing E461 region evidence for {pair}")
        pairs[pair] = state, exclusion, reason, comparison["token_glyph_changed"]
    return pairs


def check_pair_totals(scope, ledger, expected):
    """Recount from original workbook pairs, including every non-numeric exclusion."""
    counts = Counter(state or exclusion for state, exclusion, _, _ in expected.values())
    states = {state: counts[state] for state in ("i", "ii", "iii", "iv", "v")}
    totals = {
        "comparisons": len(expected),
        "instances": sum(states.values()),
        "excluded": len(expected) - sum(states.values()),
        "by_state": states,
        "ii_reconstructed": states["ii"],
        "ii_stated": 0,
    }
    for key, want in totals.items():
        if not same_json(ledger.get(key), want):
            raise ValueError(f"incorrect {scope} {key}: expected {want}, got {ledger.get(key)}")
    return counts


def mine_identities(directory, sources, profile_path, profile):
    """Use only the verified releases through this cut, including their comparative columns."""
    releases = mine.collect([str(directory / name) for name in sources])
    registry = mine.Registry(profile_path)
    if tomllib.loads(profile_path.read_text(encoding="utf-8")) != profile:
        raise ValueError("profile changed during Mine Stats replay")
    for rel in releases.values():
        path = Path(rel.path)
        if sources[path.name] != (hashlib.sha256(path.read_bytes()).hexdigest(), rel.key):
            raise ValueError(f"changed Mine Stats workbook or incorrect release for {path.name}")
    return (mine.ownership_instances(releases) + mine.quarter_sum_instances(releases)
            + mine.site_sheet_instances(releases)[0] + mine.sum_instances(releases)[0]
            + mine.subtotal_instances(releases) + mine.swr_instances(releases)
            + mine.sqs_instances(releases, registry))


def check_mine_identities(ledger, identities, files):
    if ledger["construction"] != "rounded_once":
        raise ValueError("incorrect Mine Stats construction")
    expected, reasons = Counter(), defaultdict(Counter)
    for item in identities:
        quarter, address = item["anchor"].split(":", 1)
        family, state = item["family"], item["state"]
        expected[files[quarter] + ":" + address, family, state] += 1
        if state == "v":
            reason = item["reason"]
            reasons[family]["withheld" if reason == "excluded_e818" else reason] += 1
    actual = Counter((row["at"], row["family"], row["state"]) for row in ledger["records"])
    if actual != expected:
        for kind, delta in (("missing", expected - actual), ("unexpected", actual - expected)):
            for (at, family, state), count in sorted(delta.items()):
                print(json.dumps({"stage": "mine_stats_identity_difference", "at": at, "family": family,
                                  "state": state, "difference": kind, "count": count}, ensure_ascii=False))
        raise ValueError("Mine Stats identity records differ from the independent census")
    # All eight families are reported even if a particular cut has no cumulative periods.
    families = ("ownership", "quarter_sum", "site_sheet", "sites_to_region", "region_to_total",
                "sites_to_subtotal", "sold_weighted_rate", "site_quarter_sum")
    if Counter(x["family"] for x in ledger["families"]) != Counter(families):
        raise ValueError("incorrect Mine Stats family population")
    states = Counter((x["family"], x["state"]) for x in identities)
    for row in ledger["families"]:
        family = row["family"]
        counts = {s: states[family, s] for s in ("i", "iii", "iv", "v", "np")}
        counts["n"] = sum(counts.values())
        if not same_json(row, dict(counts, family=family, v_by_reason=dict(reasons[family]))):
            raise ValueError(f"incorrect Mine Stats identity counts for {family}")
    print(f"mine_stats_identity_records={len(identities)} families={len(families)}")


def check_mine_components(ledger, identities):
    # FACT (mine_stats_census.py, J29/J37/J47). Only these three families share
    # the linear system. A joint failure leaves each separately scored state intact.
    linear = [x for x in identities if x["family"] in ("ownership", "quarter_sum", "site_sheet")]
    components, failures = mine.analyse(linear, with_values=True)
    joint_only = sum(x["joint_only"] for x in failures)
    for key, n in (("components", len(components)), ("infeasible_components", len(failures)),
                   ("joint_only", joint_only)):
        if not vintage.count_value(ledger[key]) or ledger[key] != n:
            raise ValueError(f"incorrect Mine Stats {key} count")
    if ledger["indeterminate"] != [] or len(ledger["infeasible"]) != len(failures):
        raise ValueError("incomplete Mine Stats component decisions")
    for expected, actual in zip(failures, sorted(ledger["infeasible"], key=lambda x: x["component"])):
        corrections = [{"cells": cells, "implied": {k: f"[{lo}, {hi}]" for k, (lo, hi) in bounds.items()}}
                       for cells, bounds in zip(expected["corrections"], expected["implied"], strict=True)]
        if (actual["component"] != expected["component"] or actual["cells"] != expected["cells"]
                or not isinstance(actual["anchors"], list) or sorted(actual["anchors"]) != sorted(expected["instances"])
                or actual["joint_only"] is not expected["joint_only"] or actual["minimum"] is not True
                or actual["corrections"] != corrections):
            raise ValueError(f"incorrect joint evidence for {expected['component']}")
    print(f"mine_stats_components={len(components)} infeasible={len(failures)} joint_only={joint_only}")
    return failures


def mine_conflicts(failures, identities, files, claims):
    """DESIGN (bd-504e). Keep the independent solver's alternatives intact, including joint-only failures."""
    groups = defaultdict(list)
    for row in identities:
        if row.get("component") and row["family"] in ("ownership", "quarter_sum", "site_sheet"):
            groups[row["component"]].append(row)
    cases, equivalent = [], defaultdict(list)
    for failure in failures:
        members = groups[failure["component"]]
        readings, checks = {}, []
        for row in sorted(members, key=mine.sort_key):
            for op in row["_ops"]:
                vintage, addr = op.loc.split(":", 1)
                at = files[vintage] + ":" + addr
                claim = claims[at]
                value = claim["value"]
                if (claim["vintage"] != vintage or value["kind"] != "number"
                        or value["displayed"] != op.text
                        or site_box(op.text, claim["unit"]) != (op.value - op.half, op.value + op.half)):
                    raise ValueError(f"joint check disagrees with the cited display at {at}")
                readings[op.loc] = dict(ref=op.loc, at=at, vintage=vintage, shown=op.text,
                                        period=claim["period"], unit=claim["unit"], line=claim["line"],
                                        basis=claim["ownership_basis"], printed=claim["printed_basis"],
                                        basis_evidence=claim["basis_evidence"], sha256=claim["sha256"])
            if row["family"] == "ownership":
                basis = readings[row["anchor"]]["basis"]
                if basis["kind"] != "attributable" or Fraction(basis["share"]) != row["_s"]:
                    raise ValueError(f"joint check disagrees with the ownership basis at {row['anchor']}")
            checks.append(dict(family=row["family"], state=row["state"], cells=row["cells"],
                               period=row["period"].replace(" ", "")))
        scope = {(claims[o["at"]]["subject"], o["period"][:4], o["unit"]) for o in readings.values()}
        if len(scope) != 1 or sorted(readings) != failure["cells"]:
            raise ValueError(f"inconsistent source set for {failure['component']}")
        subject, year, unit = scope.pop()
        alternatives = []
        for cells, implied in zip(failure["corrections"], failure["implied"], strict=True):
            option = []
            for ref in cells:
                lo, hi = implied[ref]
                # An unbounded endpoint carries no finite decimal approximation.
                bounds = None if "unbounded" in (lo, hi) else outward(Fraction(lo), Fraction(hi))
                option.append(dict(ref=ref, exact=[lo, hi], bounds=bounds))
            alternatives.append(option)
        # Compare the checked equations, including the order of their operands. Two identical
        # displays in different roles are not interchangeable. Never equate ambiguous cell keys.
        keys = {}
        for ref, reading in readings.items():
            claim = claims[reading["at"]]
            fields = [claim[k] for k in ("subject", "period", "line", "occurrence", "unit", "scope",
                                         "ownership_basis", "printed_basis", "basis_evidence")]
            keys[ref] = json.dumps([*fields, reading["shown"]], sort_keys=True)
        if len(set(keys.values())) == len(keys):
            signature = tuple(sorted((x["family"], x["period"], x["state"], tuple(keys[r] for r in x["cells"]))
                                     for x in checks))
            equivalent[signature].append(failure["component"])
        lines = {o["line"] for o in readings.values()}
        line = ("Gold production" if "summary:au_prod_100_koz" in lines else
                "Copper production" if "summary:cu_prod_100_kt" in lines else "Mine Stats")
        cases.append(dict(category="linked", subject=subject, period=year, line=line,
                          component=failure["component"], joint_only=failure["joint_only"], unit=unit,
                          observations=[readings[k] for k in failure["cells"]], checks=checks,
                          alternatives=alternatives))
    matches = {ref: sorted(group) for group in equivalent.values() for ref in group if len(group) > 1}
    for case in cases:
        case["same_calculation"] = matches.get(case["component"], [case["component"]])
    return cases


def check_mine_exceptions(ledger, identities):
    # analyse() has now assigned the component of each jointly infeasible identity.
    keys = ("family", "subject", "field", "group", "anchor", "cells", "certificate")
    for state, section in (("iii", "discrepancies"), ("iv", "unresolved")):
        items = [x for x in identities if x["state"] == state]
        if len(ledger[section]) != len(items):
            raise ValueError(f"incorrect Mine Stats {section} population")
        for expected, actual in zip(sorted(items, key=mine.sort_key), sorted(ledger[section], key=mine.sort_key)):
            record = {k: expected[k] for k in keys}
            record["period"] = expected["period"].replace(" ", "")
            if state == "iii":
                share = expected["share"]
                record.update(component=expected["component"], printed_share=expected["printed_share"],
                              share=mine.fstr(Fraction(share) / 100) if share is not None else None)
            else:
                record["needs"] = expected["reason"]
            if actual != record:
                raise ValueError(f"incorrect Mine Stats {section} at {expected['anchor']}: "
                                 f"expected {record}, got {actual}")


def site_coverage(population, identities, files, pairs, displayed, *, anchors):
    """Return distinct-cell counts and the eligible locators with no identity outcome."""
    eligible = {at for at, entry in population.items() if entry[0] == "numeric"}
    outcomes = defaultdict(set)
    for item in identities:
        refs = [item["anchor"]] if anchors else item["cells"]
        if (not anchors and item.get("family") == mine.SWR_FAMILY and item["certificate"] == "nil_token"):
            # FACT (mine_stats_census.decide_swr). Nil sales remove the member's
            # rate from the equation even if the issuer printed a number there.
            ops = item["_ops"]
            refs = [item["anchor"]]
            for rate, sold in zip(ops[:-1:2], ops[1:-1:2], strict=True):
                if sold.kind != "nil":
                    refs.extend((rate.loc, sold.loc))
        for ref in refs:
            if ref is None:
                continue
            quarter, address = ref.split(":", 1)
            at = files[quarter] + ":" + address
            if at in eligible:
                outcomes[item["state"]].add(at)
    # Reprinting an amount unchanged is not an arithmetic check. A reconstructed
    # restatement or a basis conflict belongs to the later appearance only.
    for (_, later), (state, _, _, _) in pairs.items():
        if later in eligible and state in ("ii", "iii"):
            outcomes[state].add(later)
    outcomes["v"].update(at for at in eligible if displayed[at][0] == "refused")
    names = {"i": "passing_identity", "ii": "explained", "iii": "discrepancy",
             "iv": "undecidable", "v": "refused"}
    counts = {name: len(outcomes[state]) for state, name in names.items()}
    hits = Counter(at for state in names for at in outcomes[state])
    uncovered = eligible - hits.keys()
    return dict(counts, numeric=len(eligible), extraction_only=len(uncovered),
                multiple_states=sum(n > 1 for n in hits.values())), uncovered


# DESIGN (bd-272.13/14, W1 T7, E846 and C1 site-sheet dictionary). Conditional
# checks only. Each weight stays in the same unit throughout the three periods.
ORE = "site:tonnes mined (thousands):open pit ore"
WASTE = "site:tonnes mined (thousands):open pit waste"
UNDERGROUND = "site:tonnes mined (thousands):underground"
PROCESSED = "site::tonnes processed (thousands)"
STRIP = "site::strip ratio"
RECOVERY = "site::recovery rate (percent)"
OXIDE = "site:tonnes processed (thousands):oxide mill"
SITE_WEIGHTS = {
    "site:cost per tonne mined ($/tonne):open pit": (ORE, WASTE),
    "site:cost per tonne mined ($/tonne):underground": (UNDERGROUND,),
    "site::g&a cost per tonne processed ($/tonne)": (PROCESSED,),
    "site::cost per tonne processed ($/tonne)": (PROCESSED,),
    **{f"site:cost per tonne processed ($/tonne):{circuit}": (f"site:tonnes processed (thousands):{circuit}",)
       for circuit in ("oxide mill", "roasters", "autoclave", "heap leach")},
    **{f"site:{heading}:{stream}": (weight,)
       for heading in ("average grade (grams per tonne)", "average grade")
       for stream, weight in (("open pit mined", ORE), ("underground mined", UNDERGROUND),
                              ("processed", PROCESSED))},
}


def site_rule(line, metal, subject):
    if line == STRIP:
        return "strip_ratio", (ORE, WASTE)
    if line in SITE_WEIGHTS:
        if not line.startswith("site:average grade"):
            return "weighted_cost", SITE_WEIGHTS[line]
        if subject == "Phoenix":
            # W1 T9. No mined-tonnage row isolates ore destined for the oxide mill.
            return "weighted_grade", (OXIDE,) if line.endswith(":processed") else ()
        return "weighted_grade", SITE_WEIGHTS[line]
    # E110. A fixed copper kt-to-lb scale cancels from the weighted mean.
    if metal == "au" and line in ("site:costs per ounce:depreciation", "site:costs per ounce:royalties"):
        return "sales_weighted_cost", ("site::sales (thousands of ounces)",)
    if metal == "cu" and line == "site:costs per pound:depreciation":
        return "sales_weighted_cost", ("site::sales (thousands of tonnes)",)
    if line == RECOVERY:
        production = "production (thousands of ounces)" if metal == "au" else "production (thousands of tonnes)"
        return "recovery", ("site::" + production,)
    if metal == "au" and line.startswith("site:recovery rate (percent):"):
        return "recovery", (line.replace("recovery rate (percent)", "production (thousands of ounces)"),)
    return None


def oxide_notes(labels):
    """Index the Phoenix grade note and period boundaries on each site sheet."""
    notes = defaultdict(list)
    for at, value in labels.items():
        sheet, address = at.rsplit("!", 1)
        if not re.fullmatch("A[0-9]+", address):
            continue
        text = str(value).strip()
        if text.startswith("For the"):
            notes[sheet].append((int(address[1:]), None))
        elif re.fullmatch(r"\d+ At Phoenix, stated grades relate to material slated for processing at the oxide mill\.",
                          text):
            notes[sheet].append((int(address[1:]), {"at": at, "text": text}))
    for rows in notes.values():
        rows.sort(key=lambda row: row[0])
    return notes


def site_box(text, unit):
    """Closed half-last-digit intervals in Claim units, including copper mass fractions."""
    if text.endswith("%") != (unit == "mass_fraction"):
        raise ValueError(f"inconsistent site rate display {text!r} for {unit}")
    digits = text.removesuffix("%")
    scale = 100 if unit == "mass_fraction" else 1
    centre = Fraction(digits) / scale
    places = len(digits.partition(".")[2])
    half = Fraction(1, 2 * scale * 10 ** places)
    # Short General strip ratios do not establish a rounding step. Require
    # the displayed point itself to fit, without inventing extra latitude.
    if unit == "ratio" and places < 2:
        half = 0
    return centre - half, centre + half


def weighted_site_bounds(previous, quarter, weights):
    """Each stream supplies positive (previous, quarter, cumulative) amount intervals."""
    low_a = high_a = low_b = high_b = 0
    for (a_min, a_max), (b_min, b_max), (total_min, total_max) in weights:
        if a_max + b_max < total_min or a_min + b_min > total_max:
            return None
        # Intersect each rectangle with the printed sum band. The smallest
        # feasible x and largest feasible y are attained together (and vice
        # versa). These corners also extremise sum(x)/(sum(x)+sum(y)) when
        # ore and waste must each reconcile separately.
        low_a += max(a_min, total_min - b_max)
        high_b += min(b_max, total_max - a_min)
        high_a += min(a_max, total_max - b_min)
        low_b += max(b_min, total_min - a_max)
    bounds = [Fraction(x * rate_a + y * rate_b, x + y)
              for x, y in ((low_a, high_b), (high_a, low_b))
              for rate_a, rate_b in zip(previous, quarter, strict=True)]
    return min(bounds), max(bounds)


def reciprocal(box):
    return 1 / box[1], 1 / box[0]


def check_site_rate(anchor, family, line, streams, groups, inputs, ambiguous):
    boxes = {}
    basis = inputs[anchor]["ownership_basis"]
    unit = inputs[anchor]["unit"]
    for role, group in groups.items():
        for field, refs in group.items():
            if len(refs) != 1:
                return {"result": "unavailable", "reason": "missing" if not refs else "duplicate",
                        "role": role, "line": field}
            at = refs[0]
            cell = inputs[at]
            owner = cell["ownership_basis"]
            reason = cell["status"]
            if not reason:
                if at in ambiguous:
                    reason = "ambiguous_site_column"
                elif owner["kind"] == "unprinted":
                    reason = "unprinted_basis"
                elif owner != basis:
                    reason = "changed_basis"
                elif cell["display_kind"] != "shown":
                    reason = cell["display_kind"]
                elif "support_note" in cell and cell["support_note"] is None:
                    reason = "missing_oxide_note"
                elif field != line and cell["unit"] != ("koz" if "(thousands of ounces)" in field else "kt"):
                    reason = "wrong_weight_unit"
                elif field == line and cell["unit"] != unit:
                    reason = "changed_rate_unit"
            if reason:
                return {"result": "unavailable", "reason": reason, "at": at}
            box = site_box(cell["text"], cell["unit"])
            if field != line and box[0] <= 0:
                return {"result": "unavailable", "reason": "nonpositive_weight", "at": at}
            if field == line and family == "recovery" and (unit != "mass_fraction" or box[0] <= 0 or box[1] > 1):
                return {"result": "unavailable", "reason": "recovery_domain", "at": at}
            boxes[role, field] = box
    target = boxes["target", line]
    if line == STRIP:
        ore, waste = boxes["target", ORE], boxes["target", WASTE]
        implied = waste[0] / ore[1], waste[1] / ore[0]
    else:
        weights = [(boxes["previous", w], boxes["quarter", w], boxes["target", w]) for w in streams]
        previous, quarter = boxes["previous", line], boxes["quarter", line]
        # HYPOTHESIS. If recovered metal P and feed metal P/R both add,
        # then 1/R is a production-weighted mean. No feed grade is assumed.
        if family == "recovery":
            previous, quarter = reciprocal(previous), reciprocal(quarter)
        implied = weighted_site_bounds(previous, quarter, weights)
        if implied is None:
            failures = {"recovery": "infeasible_production", "sales_weighted_cost": "infeasible_sales"}
            return {"result": failures.get(family, "infeasible_tonnes")}
        if family == "recovery":
            implied = reciprocal(implied)
    fits = max(implied[0], target[0]) <= min(implied[1], target[1])
    bounds = {"implied": list(map(str, implied)), "printed": list(map(str, target))}
    if not fits and line == STRIP and target[0] == target[1]:
        return dict(bounds, result="unavailable", reason="unknown_strip_precision")
    return dict(bounds, result="fits" if fits else "infeasible_rate")


def site_checks(cells, displayed, labels, claims, uncovered):
    """Check site rates after Claim reconciliation. Never alter the scored ledger."""
    index, columns = defaultdict(list), defaultdict(set)
    notes = oxide_notes(labels)
    targets = []
    for at, (cell, _) in sorted(cells.items()):
        line = cell["line"]
        if cell["scope"]["kind"] != "site" or not line.startswith("site:"):
            continue
        sheet, address = at.rsplit("!", 1)
        metal = detail_metal(labels[sheet + "!A1"], sheet)
        key = cell["subject"], metal, cell["vintage"], cell["period"]
        # As in series_key, Pueblo Viejo's move adds a redundant unit to the section.
        line = line.replace("site:costs per ounce ($/oz):", "site:costs per ounce:")
        index[key, line].append(at)
        columns[key].add((sheet, address.rstrip("0123456789")))
        if line == STRIP or cell["period"][4:] in mine.CUM.values():
            if rule := site_rule(line, metal, cell["subject"]):
                targets.append((at, key, line, *rule))
    ambiguous = {at for (key, _), refs in index.items() if len(columns[key]) > 1 for at in refs}
    inputs, checks, counts = {}, [], defaultdict(Counter)
    outcomes = defaultdict(set)

    def cite(ref):
        cell, status = cells[ref]
        if ref in displayed:
            kind, text = displayed[ref]
        else:
            value = claims[ref]["value"]
            kind, text = value["kind"], value.get("token")
        inputs[ref] = dict(cell, status=status, display_kind=kind, text=text, claim_id=claims[ref]["claim_id"])
        if cell["subject"] == "Phoenix" and cell["line"].startswith("site:average grade"):
            sheet, address = ref.rsplit("!", 1)
            row = int(re.sub("^[A-Z]+", "", address))
            # A period heading before a note prevents borrowing the next block's note.
            inputs[ref]["support_note"] = next((note for n, note in notes[sheet] if n > row), None)

    for ref in uncovered:
        cite(ref)
    for at, key, line, family, streams in targets:
        subject, metal, vintage, period = key
        groups = {"target": key}
        fields = (line, *streams)
        if line != STRIP:
            q = int(vintage[-1])
            year = period[:4]
            if mine.CUM.get(q) != period[4:] or int(vintage[:4]) - int(year) not in (0, 1):
                raise ValueError(f"invalid cumulative period at {at}")
            groups["previous"] = subject, metal, vintage[:5] + str(q - 1), year + mine.PREV_KIND[q]
            groups["quarter"] = subject, metal, vintage, year + f"Q{q}"
        refs = {role: {field: index.get((block, field), []) for field in fields} for role, block in groups.items()}
        # Keep a nil target when a component rate is numeric, e.g. Turquoise
        # Ridge royalties in 2024Q4. A missing total must not read as zero.
        if not any(ref in displayed for group in refs.values() for ref in group[line]):
            continue
        used = {ref for group in refs.values() for matches in group.values() for ref in matches}
        for ref in used:
            if ref not in inputs:
                cite(ref)
        if streams:
            outcome = check_site_rate(at, family, line, streams, refs, inputs, ambiguous)
        else:
            outcome = {"result": "unavailable", "reason": "missing_oxide_ore_mined"}
        checks.append(dict(outcome, anchor=at, metal=metal, family=family, operands=refs))
        counts[family][outcome["result"]] += 1
        outcomes[outcome["result"]].update(used & uncovered)
    hits = Counter(ref for refs in outcomes.values() for ref in refs)
    outcomes["no_check"] = uncovered - hits.keys()
    summary = {"by_family": counts, "extraction_only": len(uncovered),
               "distinct_cells": {result: len(refs) for result, refs in outcomes.items()},
               "multiple_results": sum(n > 1 for n in hits.values())}
    return {"scope": "conditional_known_file", "summary": summary, "inputs": inputs, "checks": checks,
            "assumptions": {"recovery": "Production P and implied feed metal P/R both add over these periods.",
                            "sales_weighted_cost": "Royalties and depreciation use metal sold (C1, E110)."},
            "cells_by_result": {result: sorted(refs) for result, refs in outcomes.items()}}


def detail_unit(row, heading):
    # DESIGN (bd-272.8). A percentage format scales the display, never the stored fraction.
    if heading in ("average grade", "recovery rate (percent)"):
        try:
            sections, _ = parse_format(row["fmt"])
        except Unsupported as error:
            raise ValueError(f"unknown percentage format for {locator(row)}") from error
        scales = {percent for _, percent, token in sections if token is None}
        if scales == {True}:
            return "mass_fraction"
        if scales == {False} and heading.endswith("(percent)"):
            return "percent"
    units = {
        "($/tonne)": "usd_per_t", "($ millions)": "usd_m", "(grams per tonne)": "g_per_t",
        "($/oz)": "usd_per_oz", "costs per ounce": "usd_per_oz",
        "($/lb)": "usd_per_lb", "costs per pound": "usd_per_lb",
        "(thousands of ounces)": "koz", "(thousands of tonnes)": "kt",
        "tonnes mined (thousands)": "kt", "tonnes processed (thousands)": "kt",
        "(millions of pounds)": "Mlb", "strip ratio": "ratio",
    }
    for suffix, unit in units.items():
        if heading.endswith(suffix):
            return unit
    raise ValueError(f"unknown detail unit for {locator(row)}: {heading}")


def row_metadata(row, profile, subject):
    metric, unit_evidence = metric_label(row, profile.get("mine_stats_label_alias", []))
    if row["view"] == "summary":
        unit = re.search(r"_(koz|kt|usd_per_oz|usd_per_lb)$", metric)
        if not unit:
            raise ValueError(f"unknown summary unit for {locator(row)}")
        unit = unit[1]
        line = "summary:" + metric
    elif row["view"] == "minestats":
        section = (row["section"] or "").casefold()
        line = f"site:{section}:{metric.casefold()}"
        unit = detail_unit(row, section or metric.casefold())
    else:
        raise ValueError(f"unknown independent view for {locator(row)}")

    printed = {"kind": "unprinted"}
    match = re.fullmatch(r"[^%]*\(([0-9]+(?:\.[0-9]+)?)%\)\s*[0-9]{0,2}", row["site_raw"])
    if match:
        share = Fraction(match[1]) / 100
        if not 0 < share <= 1:
            raise ValueError(f"invalid printed share for {locator(row)}")
        printed = ({"kind": "consolidated100"} if share == 1 else
                   {"kind": "attributable", "source": "printed", "share": str(share)})
    elif re.fullmatch(r"[^%]+ 100%", row["site_raw"]):
        printed = {"kind": "consolidated100"}
    elif "%" in row["site_raw"]:
        raise ValueError(f"unknown printed share for {locator(row)}")
    basis, evidence = printed, None
    if "_prod_100_" in (row["field"] or ""):
        basis = {"kind": "consolidated100"}
    elif match:
        for rule in profile.get("printed_share_correction", []):
            if rule["subject"] == subject and rule["printed"] == match[1]:
                basis = {"kind": "attributable", "source": "registry",
                         "share": str(Fraction(rule["num"], rule["den"]))}
                evidence = rule["evidence"]
                break
    return {"line": line, "occurrence": 0, "unit": unit, "unit_evidence": unit_evidence,
            "label_as_printed": row["metric"] + str(row.get("metric_fn") or ""),
            "printed_basis": printed, "ownership_basis": basis, "basis_evidence": evidence}


def independent_cells(rows, profile, sources, stored):
    aliases = {row["label"]: row["subject"] for row in profile["share"] if "label" in row}
    # DESIGN (bd-272.4). The gold registry omits copper sites. Require a named
    # detail column in the same W1 release before admitting an unlisted site.
    scopes = {s["name"]: s.get("kind", "site") for s in profile["subject"]}
    scopes.update({"Total Gold": "company", "Total Copper": "company"})
    details = {(r["file"], r["site"]) for r in rows if r.get("view") == "minestats"}
    cells = {}
    population = {}
    versions = {}
    for row in rows:
        at = locator(row)
        if at in cells:
            raise ValueError(f"duplicate independent locator {at}")
        subject = aliases.get(row["site"], row["site"])
        scope = scopes.get(subject)
        if scope is None and (row["file"], row["site"]) in details:
            scope = "site"
        if not scope:
            raise ValueError(f"unknown independent scope for {at}")
        sha256, vintage = sources[at.split(":", 1)[0]]
        if release(row) != vintage:
            raise ValueError(f"incorrect independent release for {at}")
        raw = row["value"]
        numeric = type(raw) in (int, float)
        if (numeric != (at in stored) or (numeric and float(stored[at]) != raw)
                or (not numeric and raw is not None and not isinstance(raw, str))):
            raise ValueError(f"independent reads disagree for {at}")
        record = status_record(row, profile["subject_status"])
        status = numeric_status(record)
        key = {"issuer": "barrick", "subject": subject, "period": row["period"],
               "vintage": vintage, "sha256": sha256, "scope": {"kind": scope},
               "status_evidence": record.get("evidence"), **row_metadata(row, profile, subject)}
        if scope == "region":
            if (subject, vintage) not in versions:
                versions[subject, vintage] = map_version(profile, subject, vintage)
            key["scope"]["map_version"] = versions[subject, vintage]
        cells[at] = key, status
        if scope != "site" or row["period"][4:] not in ("Q1", "Q2", "Q3", "Q4"):
            continue
        if status == "withheld":
            category = "not_published"
        elif status == "disposed" and raw == 0:
            category = "post_disposal_zero"
        else:
            category = "numeric" if numeric else "placeholder"
        population[at] = [category, subject, row["period"], raw]
    return cells, population


def site_quarters(population, displayed, path, comparing):
    data = json.dumps(population, sort_keys=True, ensure_ascii=False, allow_nan=False,
                      separators=(",", ":")).encode()
    if path is not None:
        if comparing:
            if path.read_bytes() != data:
                raise ValueError(f"independent site-quarter population differs from {path}")
        else:
            with path.open("xb") as output:
                output.write(data)
    counts = Counter(row[0] for row in population.values())
    refused = sum(row[0] == "numeric" and displayed[at][0] == "refused"
                  for at, row in population.items())
    print("mine_stats_site_quarters=" + json.dumps(
        {"display_refused": refused, "numeric": counts.pop("numeric", 0)}, sort_keys=True))
    print("mine_stats_exclusions=" + json.dumps(counts, sort_keys=True))
    print("mine_stats_population_sha256=" + hashlib.sha256(data).hexdigest())


def same_decimal(actual, expected):
    if not isinstance(actual, str) or not re.fullmatch(r"[+-]?[0-9]+(?:\.[0-9]+)?(?:[Ee][+-]?[0-9]+)?", actual):
        return False
    try:
        return Decimal(actual) == Decimal(expected)
    except InvalidOperation:
        return False


def number_value(stored, display, status):
    if status and Decimal(stored).is_zero():
        return {"kind": "nil", "reason": status, "token": stored}
    kind, text = display
    return {"kind": "number", "stored": stored,
            "under_status": "after_disposal" if status == "disposed" else status,
            "displayed": None if kind == "refused" else text,
            "display_refusal": text.removeprefix("REFUSED:") if kind == "refused" else None}


def aisc_period(sheet):
    if match := re.fullmatch(r"Q([1-4]) (\d{4})", sheet):
        return match[2] + "Q" + match[1]
    head, _, year = sheet.rpartition(" ")
    suffix = {"": "FY", "YTD Dec 31": "FY", "YTD Q2": "H1", "YTD June 30": "H1",
              "YTD Q3": "9M", "YTD Sept 30": "9M"}.get(head)
    if suffix is None or not re.fullmatch(r"\d{4}", year):
        raise ValueError(f"unknown AISC observation period {sheet}")
    return year + suffix


def aisc_key(prefix, line, subject, quarter, note, profile, share_labels):
    """Derive the line key from its heading, table and observations, never from the receipt."""
    period = aisc_period(prefix.split(":", 1)[1][:-1])
    first, last = period_bounds(period)
    if last > quarter:
        raise ValueError(f"future AISC observation in {prefix}")
    line = line.lower()
    line = {"cos/oz": "cost of sales per ounce", "tcc/oz": "total cash costs per ounce",
            "aisc/oz": "all-in sustaining costs per ounce"}.get(line, line)
    ounces = line.startswith("ounces sold")
    unit = "koz" if ounces else "usd_per_oz" if "per ounce" in line else "usd_m"
    scope = {"kind": "site"}
    if region_members(profile, subject, quarter):
        scope = {"kind": "region", "map_version": map_version(profile, subject, quarter)}
    record = status_record({"site": subject, "period": period}, profile.get("subject_status", []))
    key = {"subject": subject, "period": period, "vintage": quarter, "scope": scope,
           "status_evidence": record.get("evidence"),
           "unit": unit, "line": "ounces sold" if ounces else line,
           "occurrence": 0, "printed_basis": {"kind": "unprinted"},
           "ownership_basis": {"kind": "unprinted"}, "basis_evidence": None}
    # DESIGN. The footnote specifies attribution but prints no fraction. A reprint
    # cannot supply a missing share for an earlier observation or a whole half-year.
    if note and (line == "cost of sales per ounce" or ounces):
        share = next((s for s in profile.get("share", []) if s["subject"] == subject), None)
        required = {quarter} | {f"{first[:4]}Q{q}" for q in range(int(first[-1]), int(last[-1]) + 1)}
        # DESIGN. An original-quarter ounces row cites its own attributable label.
        # Comparative and cumulative rows also need every observation's published share.
        original = ounces and period == quarter
        if share and (original or all((q, subject) in share_labels for q in required)):
            key["ownership_basis"] = {"kind": "attributable", "source": "registry",
                                      "share": str(Fraction(share["num"], share["den"]))}
            if original:
                key["basis_evidence"] = f"{share['evidence']}; {prefix}{note}"
            else:
                labels = sorted({share_labels[q, subject] for q in required})
                key["basis_evidence"] = f"{share['evidence']} at {prefix}{note}. Confirmed by {', '.join(labels)}"
    return key


def check_aisc_keys(keys, claims):
    for at, key in keys.items():
        if at not in claims:
            raise ValueError(f"missing AISC Claim at {at}")
        # check_claims already compared the value with the stored number and issuer status.
        numeric = claims[at]["value"]["kind"] == "number"
        metadata = dict(key, knowledge="known" if numeric else "unknown",
                        evidence="issuer_assertion" if numeric else "assumed")
        for field, expected in metadata.items():
            if field not in claims[at] or not same_json(claims[at][field], expected):
                raise ValueError(f"incorrect AISC {field} at {at}")


def aisc_reprints(keys, claims, sources, ledger):
    """Keep the operating and sustaining occurrences separate even when a row or column moves."""
    groups = defaultdict(dict)
    for at, key in keys.items():
        group = groups[key["subject"], key["period"], key["line"], key["occurrence"]]
        if key["vintage"] in group:
            raise ValueError(f"ambiguous AISC reprint at {at}")
        group[key["vintage"]] = at
    expected = {}
    for group in groups.values():
        first, *later = (group[q] for q in sorted(group))
        for current in later:
            # Both keys, stored values, displays and withheld tokens were checked against
            # the originals. Do not presume a later disclosure authorizes a restatement.
            a, b = (claims[at]["value"] for at in (first, current))
            if any(keys[first][k] != keys[current][k] for k in ("ownership_basis", "scope", "unit")):
                raise ValueError(f"changed AISC perimeter needs review at {first} and {current}")
            if a["kind"] == b["kind"] == "number":
                if a["displayed"] is None or a["displayed"] != b["displayed"]:
                    raise ValueError(f"changed AISC rate or total needs review at {first} and {current}")
                expected[first, current] = "i", None, None, False
            elif a["kind"] == "nil" and a == b:
                expected[first, current] = None, "non_numeric_comparison", None, False
            else:
                raise ValueError(f"changed AISC publication status at {first} and {current}")
    actual = receipt_pairs(ledger, sources, claims)
    if actual.keys() != expected.keys():
        raise ValueError(f"missing or unexpected AISC reprint {min(actual.keys() ^ expected.keys())}")
    for entry in ledger["entries"]:
        comparison = entry["comparison"]
        if (any(entry.get(k) is not None for k in ("explanation", "layer", "disclosed", "missing_fact"))
                or comparison.get("disclosures", []) != [] or comparison.get("rounding_only") is not None
                or comparison.get("interpretation") is not None):
            raise ValueError(f"unsupported AISC reprint explanation at {entry['current'][0]['at']}")
    for pair, result in expected.items():
        if actual[pair] != result:
            raise ValueError(f"incorrect AISC reprint classification at {pair}")
    return expected


def arithmetic_inputs(row, claims):
    """A moved column preserves an input. A swapped role, ownership basis or occurrence need not."""
    inputs = Counter()
    for operand in row["cited"]["operands"]:
        if operand["role"] == "label_check":
            continue
        claim = claims[operand["at"]]
        key = [claim[k] for k in ("subject", "period", "line", "occurrence", "unit", "ownership_basis", "scope")]
        inputs[operand["role"], json.dumps(key, sort_keys=True), operand["v"]] += 1
    return inputs


def identity_history(rows, claims, reasons):
    """Reconstruct adjacent steps from checked operands, independently of the report's history."""
    first = claims[rows[0]["at"]]
    sequence, steps = [], []
    prior_inputs = None
    for i, row in enumerate(rows):
        at, state = row["at"], row["state"]
        claim = claims[at]
        sequence.append(dict(at=at, release=claim["vintage"], sha256=claim["sha256"], state=state))
        inputs = arithmetic_inputs(row, claims)
        if i:
            before = rows[i - 1]
            changed = prior_inputs != inputs
            if (not changed and state == before["state"]
                    and reasons.get(at) == reasons.get(before["at"])):
                kind = "persisted"
            elif before["state"] == "iii" and state in ("i", "ii") and changed:
                kind = "corrected"
            elif before["state"] == "i" and state == "iii":
                kind = "broken"
            else:
                kind = "reclassified"
            steps.append({"from": f"/sequence/{i - 1}", "to": f"/sequence/{i}",
                          "kind": kind, "operands_changed": changed})
        prior_inputs = inputs
    if not steps:
        steps.append({"from": "/sequence/0", "to": "/sequence/0", "kind": "single_vintage", "operands_changed": None})
    return dict(family=rows[0]["family"], subject=first["subject"], period=first["period"],
                total={"at": rows[0]["at"], "sha256": first["sha256"]}, first_registered=sequence[0],
                sequence=sequence, steps=steps, ambiguous_vintages=[])


def check_histories(payload, claims, reprints, reasons):
    """Use the independent first-to-reprint pairs to count each arithmetic observation once."""
    section = payload["issuer_consistency"]
    if section["unkeyed"] != []:
        raise ValueError("unkeyed AISC observation in a fully keyed workbook population")
    first = {later: orig for orig, later in reprints}
    groups = defaultdict(list)
    counts = dict(first_registered=Counter(), all_files=Counter())
    for row in payload["instances"]:
        groups[first.get(row["at"], row["at"])].append(row)
        counts["all_files"][row["family"], row["state"]] += 1
    histories = {}
    for at, rows in groups.items():
        rows.sort(key=lambda r: claims[r["at"]]["vintage"])
        history = identity_history(rows, claims, reasons)
        histories[at] = history
        counts["first_registered"][history["family"], rows[0]["state"]] += 1
    unseen = set(histories)
    for history in section["transitions"]:
        at = history["total"]["at"]
        if at not in unseen or not same_json(histories[at], history):
            raise ValueError(f"incorrect or duplicate AISC history at {at}")
        unseen.remove(at)
    if unseen:
        raise ValueError(f"missing AISC history at {min(unseen)}")
    for name, population in counts.items():
        source = "instances" if name == "all_files" else "issuer_consistency.transitions.first_registered"
        totals = section["within_vintage"][name]
        if set(totals) != set(vintage.AISC_FAMILIES.values()):
            raise ValueError(f"incorrect {name} AISC families")
        for family, total in totals.items():
            states = total["states"]
            if set(states) != set(vintage.AISC_STATES):
                raise ValueError(f"incorrect {name} states for {family}")
            for state, item in states.items():
                selector = f"{source}[family={family},state={state}]"
                if vintage.cited_count(item["n"], "report.record_count", selector) != population[family, state]:
                    raise ValueError(f"incorrect {name} count for {family} state {state}")
            n = sum(population[family, state] for state in states)
            if vintage.cited_count(total["n"], "report.record_count", f"{source}[family={family}]") != n:
                raise ValueError(f"incorrect {name} total for {family}")
    return histories


def regional_note(entry, claim, profile, labels, sources):
    """Bind a perimeter change to the original footnote and its registered coverage."""
    note, = (n for n in profile["restatement_note"] if n["id"] == "E461")
    at = note["file_name"] + ":" + note["locator"]
    digest, release = sources[note["file_name"]]
    start, end = period_bounds(claim["period"])
    scopes = [s for s in profile["restatement_scope"] if s["note"] == note["id"]
              and (s["subject"], s["line"]) == (claim["subject"], claim["line"])
              and s["period_from"] <= start and end <= s["period_to"]]
    if (len(scopes) != 1 or max(release, note["from_quarter"]) > claim["vintage"]
            or " ".join(labels[at].split()) != " ".join(note["quoted_text"].split())):
        raise ValueError(f"unconfirmed regional disclosure for {claim['at']}")
    scope = {k: v for k, v in scopes[0].items() if k != "note"}
    scope.update(unit=claim["unit"], occurrence=claim["occurrence"])
    expected = dict(note_id=note["id"], at=at, sha256=digest, source_release=release,
                    from_quarter=note["from_quarter"], quoted_text=note["quoted_text"],
                    evidence=note["evidence"], scope=scope)
    item, = entry["comparison"]["disclosures"]
    if not same_json(expected, {k: item.get(k) for k in expected}):
        raise ValueError(f"incorrect regional disclosure for {claim['at']}")
    return {"at": at, "text": note["quoted_text"]}


def review_cases(claims, expected, histories, instances, exceptions, cost_checks):
    """Project checked fields only. Never copy unverified prose or a proposed review decision."""
    def observation(at):
        claim = claims[at]
        value = claim["value"]
        shown = value.get("displayed") if value["kind"] == "number" else value.get("token")
        return dict(at=at, vintage=claim["vintage"], unit=claim["unit"], kind=value["kind"],
                    shown=shown, basis=claim["ownership_basis"], printed=claim["printed_basis"])

    cases = []
    for (a, b), (_, _, reason, glyph) in sorted(expected.items()):
        if not reason and not glyph:
            continue
        claim = claims[b]
        pair = [observation(a), observation(b)]
        case = dict(category=reason or "glyph", subject=claim["subject"], period=claim["period"],
                    line=claim["line"], observations=pair)
        if (reason == "value" and claims[a]["unit"] == claim["unit"]
                and claims[a]["ownership_basis"] == claim["ownership_basis"]
                and all(o["kind"] == "number" and re.fullmatch(r"[+-]?[0-9]+(?:\.[0-9]+)?", o["shown"] or "")
                        for o in pair)):
            # Only subtract like-for-like decimal displays. Percentages, formatted
            # dashes and changes of basis stay visible as two separate assertions.
            case["change"] = format(Decimal(pair[1]["shown"]) - Decimal(pair[0]["shown"]), "+f")
        cases.append(case)
    for at, history in sorted(histories.items()):
        sequence = history["sequence"]
        states = {item["state"] for item in sequence}
        category = next((s for s in ("iii", "v", "iv", "ii") if s in states), None)
        if not category:
            continue
        observations = []
        for item in sequence:
            ref = item["at"]
            row = instances[ref, history["family"]]
            data = observation(ref)
            exception = exceptions.get(ref, {})
            data.update(state=item["state"], inputs=[])
            if item["state"] == "iv":
                data["reason"] = exception["reason_code"]
                data["missing_fact"] = exception["missing_fact"]
                data["closing_document"] = exception["closing_document"]
                if ref in cost_checks:
                    data["cost_check"] = cost_checks[ref]
            elif item["state"] == "ii":
                data["rule"] = exception["rule"]
            for op in row["cited"]["operands"]:
                loc = op["at"]
                if op["role"] == "label_check":
                    data["inputs"].append(dict(at=loc, role="label_check", shown=op.get("token", op.get("v"))))
                else:
                    source = claims[loc]
                    data["inputs"].append(dict(observation(loc), role=op["role"], subject=source["subject"],
                                               line=source["line"], occurrence=source["occurrence"]))
            if item["state"] == "iii":
                data["footing"] = {d["name"]: d["v"] for d in row["cited"]["derived"]}
                certificate = exception["certificate"]
                data["footing"].update(sign_flip=certificate["sign_flip_witness"],
                                       lines=[op["v"] for op in row["cited"]["operands"] if op["role"] == "line"],
                                       rounded_once=certificate["alternate_consistent"])
            observations.append(data)
        cases.append(dict(category=category, subject=history["subject"], line=claims[at]["line"],
                          period=history["period"], observations=observations, steps=history["steps"]))
    return cases


def aisc_targets(prefix, cells, shown, quarter, profile, share_labels, *, keys=None):
    """Use the same visible subject columns and family labels as the independent readers."""
    labels = {int(ref[1:]): census2.norm(text).lower() for ref, text in cells.items()
              if re.fullmatch(r"A[0-9]+", ref)}
    if "cost of sales applicable to gold production" not in labels.values():
        return {}
    cost, ounces, cos, _, heads = region_census.layout(cells)
    note = share_census.sheet_layout(cells)[3]
    rows = {
        "TCC": census2.required_row(labels, "Total cash costs"),
        "AISC": census2.required_row(labels, "All-in sustaining costs"),
        "COS/oz": cos,
        "TCC/oz": census2.required_row(labels, "Total cash costs per ounce", "tcc/oz"),
        "AISC/oz": census2.required_row(labels, "All-in sustaining costs per ounce", "aisc/oz"),
    }
    tcc, aisc = rows["TCC"], rows["AISC"]
    if not cost < tcc < aisc:
        raise ValueError(f"out-of-order AISC totals in {prefix}")
    operating = sorted(r for r in labels if cost <= r < tcc and labels[r])
    sustaining = sorted(r for r in labels if tcc < r < aisc and labels[r])
    nci = [r for r in operating + sustaining if labels[r] == "non-controlling interests"]
    # DESIGN (bd-272.10). Footings cite their summands. Rounded rates also cite
    # the lines that determine the numerator's rounding interval (plan §21.8).
    inputs = {
        "TCC": {"total": [tcc], "line": operating},
        "AISC": {"total": [aisc], "line": [tcc] + sustaining, "counted": operating},
        "COS/oz": {"rate": [cos], "ounces": [ounces], "numerator": [cost], "nci_line": nci},
        "TCC/oz": {"rate": [rows["TCC/oz"]], "ounces": [ounces], "numerator": [tcc], "counted": operating},
        "AISC/oz": {"rate": [rows["AISC/oz"]], "ounces": [ounces], "numerator": [aisc],
                    "counted": operating + sustaining},
    }
    column = {"line": operating + sustaining, "total": [tcc, aisc], "ounces": [ounces],
              "rate": [cos, rows["TCC/oz"], rows["AISC/oz"]]}
    # DESIGN. Earlier tables also print co-product rates below the primary rates.
    # Stop before the supporting schedules, which can repeat the same labels.
    last = rows["AISC/oz"]
    if labels.get(last + 1) == "all-in sustaining costs per ounce (on a co-product basis)":
        last += 1
    detail = sorted(r for r in labels if cost <= r <= last and labels[r])
    targets = {}
    for col, subject in heads.items():
        if keys is not None:
            seen = Counter()
            for r in detail:
                at = f"{prefix}{col}{r}"
                if at in keys:
                    raise ValueError(f"duplicate AISC cell at {at}")
                evidence = note
                if r == ounces:
                    evidence = f"A{r}" if "attributable basis" in labels[r] else None
                entry = aisc_key(prefix, labels[r], subject, quarter, evidence, profile, share_labels)
                entry["occurrence"] = seen[entry["line"]]
                seen[entry["line"]] += 1
                keys[at] = entry
        values = (census2.val(cells, f"{col}{r}", shown) for group in column.values() for r in group)
        unpublished = all(kind == "place" or (kind == "num" and value == 0) for kind, value in values)
        # FACT (E860). Only operating NCI changes the earlier cost-of-sales basis.
        adjustments = (census2.val(cells, f"{col}{r}") for r in nci if r < tcc)
        needs_share = any(kind == "num" and value != 0 for kind, value in adjustments)
        for family, row in rows.items():
            required = column if unpublished else inputs[family]
            citations = Counter((f"{prefix}{col}{r}", role) for role, group in required.items() for r in group)
            key = f"{prefix}{col}{row}", vintage.AISC_FAMILIES[family]
            if family == "COS/oz" and not unpublished and needs_share:
                if not note:
                    raise ValueError(f"missing cost-of-sales footnote at {key[0]}")
                citations[prefix + note, "label_check"] += 1
                members = region_members(profile, subject, quarter)
                if members:
                    present = [name for name in heads.values() if name in members]
                    if not present or len(set(present)) != len(present):
                        raise ValueError(f"missing or duplicate regional members at {key[0]}")
                    for member_col, name in heads.items():
                        if name in members:
                            citations[f"{prefix}{member_col}{cos}", "member_rate"] += 1
                            citations[f"{prefix}{member_col}{ounces}", "member_ounces"] += 1
                else:
                    label = share_labels.get((quarter, subject))
                    if not label:
                        raise ValueError(f"no matching {quarter} ownership label for {subject} at {key[0]}")
                    citations[label, "label_check"] += 1
            for rule in profile.get("reconstruction", []):
                if (f"{rule['table_file']}:{rule['sheet']}!", rule["subject"], rule["family"]) != (
                        prefix, subject, key[1]):
                    continue
                base = f"{rule['component_file']}:{rule['component_sheet']}!"
                citations[base + rule["component_cell"], "component"] += 1
                for check in profile["label_check"]:
                    if check["set"] == rule["label_checks"]:
                        citations[base + check["cell"], "label_check"] += 1
            targets[key] = subject, citations, unpublished
    return targets


def check_targets(instances, targets, claims):
    actual = Counter((item["at"], item["family"]) for item in instances)
    expected = Counter(targets.keys())
    if actual != expected:
        for kind, delta in (("missing", expected - actual), ("unexpected", actual - expected)):
            for (at, family), count in sorted(delta.items()):
                print(json.dumps({"stage": "aisc_identity_difference", "at": at, "family": family,
                                  "difference": kind, "count": count}, ensure_ascii=False))
        raise ValueError("AISC identity population differs from the visible workbook tables")
    for item in instances:
        at, family = item["at"], item["family"]
        subject, required, unpublished = targets[at, family]
        if unpublished and item["state"] != "np":
            raise ValueError(f"all-zero column treated as published at {at}")
        cited = Counter((o["at"], o["role"]) for o in item["cited"]["operands"])
        if cited != required:
            raise ValueError(f"incorrect {family} target citations for {at}: "
                             f"missing {list((required - cited).elements())}, extra {list((cited - required).elements())}")
        for ref, role in required:
            if (role not in ("component", "member_rate", "member_ounces", "label_check")
                    and claims[ref]["subject"] != subject):
                raise ValueError(f"incorrect {family} subject for {ref} in {at}")


def rate_box(n, k, q):
    """US$M / koz to US$/oz, with separately rounded lines and closed half-unit boxes."""
    corners = [Fraction(1000 * (2 * n + a), 2 * q + b) for a in (-k, k) for b in (-1, 1)]
    return min(corners), max(corners)


def rounded_region_fits(used, rate):
    # DESIGN (bd-272.11). For the alternative, the sum of member weights must
    # also lie in the region's own half-unit box. Double all weights. Starting
    # at their lower bounds, allocate m-1, m or m+1 unit increments in order
    # of marginal gain. These include the extrema for m members whose ounces foot.
    def reaches(sign):
        gains = [1 + sign * (r - rate) for _, r, _ in used]
        base = sum((2 * w - 1) * g for (_, _, w), g in zip(used, gains))
        steps = sorted(gains * 2, reverse=True)
        return any(base + sum(steps[:len(used) + delta]) >= 0 for delta in (-1, 0, 1))

    return reaches(1) and reaches(-1)


def aisc_refs(required):
    refs = defaultdict(list)
    for locator, role in required.elements():
        refs[role].append(locator)
    return refs


def region_result(refs, displayed):
    def operand(at):
        return at, region_census.operand({}, displayed, at)

    members = [(a, operand(a), operand(b)) for a, b in
               zip(refs["member_rate"], refs["member_ounces"], strict=True)]
    return region_census.evaluate({"present": members, "region_rate": operand(refs["rate"][0]),
                                   "region_oz": operand(refs["ounces"][0])})


def aisc_result(target, displayed, shares):
    """Score the workbook target without using the receipt's values, input order or state."""
    subject, required, unpublished = target
    if unpublished:
        return "np", None, []
    refs = aisc_refs(required)

    def amount(at):
        kind, value = region_census.operand({}, displayed, at)
        if kind not in ("whole", "token"):
            raise ValueError(f"no whole AISC amount at {at}")
        return value

    def derived(name, value, rule, inputs):
        return {"name": name, "v": value, "rule": rule, "rules_version": "m0-ledger/1", "in": inputs}

    counted = refs["counted"]
    if refs["total"]:
        lines = refs["line"]
        total = sum(map(amount, lines))
        residual = amount(refs["total"][0]) - total
        # AISC's first summand is TCC. Its alternative counts the operating lines in its place.
        k = len(lines) + len(counted) - bool(counted)
        return "iii" if residual else "i", 2 * abs(residual) <= k + 1, [
            derived("component_sum", total, "aisc.footing.component_sum", lines),
            derived("residual", residual, "aisc.footing.residual", refs["total"] + lines),
        ]

    n, q, r = (amount(refs[role][0]) for role in ("numerator", "ounces", "rate"))
    if not q or not r:
        return ("np" if q == r else "v"), None, []
    if q < 0:
        raise ValueError(f"negative ounces at {refs['ounces'][0]}")
    k = len(counted) or 1
    lo, hi = rate_box(n, k, q)
    inputs = refs["ounces"] + refs["numerator"] + counted
    # FACT (fmine-public::citation::derived). These are the unadjusted bounds,
    # even where the decision needs a share, a regional weighting or E816.
    values = [
        derived("k", k, "ledger.count", counted or refs["numerator"]),
        derived("range_lo", Decimal(math.floor(lo * 1000)) / 1000, "aisc.rate_interval", inputs),
        derived("range_hi", Decimal(math.ceil(hi * 1000)) / 1000, "aisc.rate_interval", inputs),
    ]

    def fits(bounds):
        low, high = bounds
        return 2 * low <= 2 * r + 1 and 2 * high >= 2 * r - 1

    if refs["member_rate"]:
        verdict, _, _, used, _, _, _ = region_result(refs, displayed)
        if verdict == "refused":
            return "v", None, values
        ok, alternate = verdict == "not_refuted", rounded_region_fits(used, r)
    elif refs["label_check"] and not refs["component"]:
        ok = alternate = share_census.check(shares[subject], n, q, r)[0]
    else:
        ok, alternate = fits((lo, hi)), fits(rate_box(n, 1, q))
        if not ok and refs["component"]:
            component, = refs["component"]
            if fits(rate_box(n + amount(component), k + 1, q)):
                return "ii", None, values
    return ("i", alternate, values) if ok else ("iv", None, values)


def thousandths(ticks):
    return f"{'-' if ticks < 0 else ''}{abs(ticks) // 1000}.{abs(ticks) % 1000:03d}"


def outward(lo, hi):
    return [thousandths(math.floor(lo * 1000)), thousandths(math.ceil(hi * 1000))]


def rate_difference(r, lo, hi):
    """Distance between closed intervals, before rounding either endpoint for display."""
    above, below = Fraction(2 * r - 1, 2) - hi, lo - Fraction(2 * r + 1, 2)
    gap = max(above, below)
    if gap <= 0:
        return None
    return dict(rate_usd_oz=outward(lo, hi), direction="above" if above > 0 else "below",
                gap_usd_oz=str(gap), gap_floor=thousandths(math.floor(1000 * gap)))


def implied_sold(n, r, factor):
    """Appendix K.4, positive printed USD million and USD/oz, one rounding step each."""
    return (1000 * factor * (2 * n - 1) / (2 * r + 1),
            1000 * factor * (2 * n + 1) / (2 * r - 1))


def cost_rates(targets, displayed, profile):
    """Calculate within one worksheet scope. Only visible columns enter the K.4 report."""
    shares = {s["subject"]: Fraction(s["num"], s["den"]) for s in profile.get("share", [])}
    records, failures, checks = [], [], {}
    # DESIGN. Match the three rates on their actual ounces cell, never on site and period
    # alone. A later comparative may use a different column, basis or set of amounts.
    siblings = defaultdict(dict)
    for (at, family), (subject, required, unpublished) in targets.items():
        if family in ("tcc_per_oz", "aisc_per_oz") and not unpublished:
            refs = aisc_refs(required)
            if not refs["component"]:
                siblings[refs["ounces"][0]][family] = (refs["numerator"][0], at)

    def whole(at):
        kind, value = region_census.operand({}, displayed, at)
        return value if kind == "whole" else None

    for (at, family), (subject, required, unpublished) in targets.items():
        if family != "cos_per_oz":
            continue
        file, address = at.split(":", 1)
        sheet, cell = address.rsplit("!", 1)
        key = dict(file=file, sheet=sheet, column=re.sub(r"\d+$", "", cell), subject=subject)
        record = dict(key, state="refused")
        records.append(record)
        if unpublished:
            continue
        refs = aisc_refs(required)
        ounces = refs["ounces"][0]
        n, q, r = map(whole, (refs["numerator"][0], ounces, at))
        if refs["member_rate"]:
            verdict, _, _, used, excluded, lo, hi = region_result(refs, displayed)
            if verdict == "refuted":
                checks[at] = dict(rate_difference(r, lo, hi), members=[ref for ref, _, _ in used],
                                  excluded=excluded)
            continue
        if any(v is None or v < 1 for v in (n, q, r)):
            continue
        # FACT (E860). A registered interest alone does not rescale a printed cost.
        share = shares.get(subject)
        factor = shares[subject] if refs["label_check"] else Fraction(1)
        lo, hi = rate_box(n, 1, q)
        check = rate_difference(r, lo * factor, hi * factor)
        if check is None:
            record["state"] = "pass"
            continue
        record["state"] = "fail"
        basis = f"{factor.numerator}/{factor.denominator}"
        low, high = implied_sold(n, r, factor)
        implied = outward(low, high)
        failures.append(dict(key, basis=basis, at_full=rate_difference(r, lo, hi) is None,
                             at_share=None if share is None else share_census.check(share, n, q, r)[0],
                             implied_oz=implied))
        # Invert at the printed cost's basis. The two inversions are alternatives.
        cost = outward((2 * r - 1) * (2 * q - 1) / (4000 * factor),
                       (2 * r + 1) * (2 * q + 1) / (4000 * factor))
        checks[at] = dict(check, factor=basis, sold_koz=q, cost_usd_m=n,
                          implied_koz=implied, implied_cost_usd_m=cost)
        # DESIGN. A separate rounded-once sensitivity, never a score or a joint
        # feasibility claim about the component lines that make up both totals.
        others = []
        for kind, (amount_at, rate_at) in sorted(siblings[ounces].items()):
            amount, rate = whole(amount_at), whole(rate_at)
            if amount and amount > 0 and rate and rate > 0:
                a, b = implied_sold(amount, rate, Fraction(1))
                low, high = max(low, a), min(high, b)
                others.append(dict(family=kind, cost_at=amount_at, rate_at=rate_at, cost_usd_m=amount,
                                   rate_usd_oz=rate, implied_koz=outward(a, b)))
        if len(others) == 2:
            checks[at]["rounded_once"] = dict(others=others, common_koz=outward(low, high) if low <= high else None)

    return checks, records, failures


def check_cost_rates(report, targets, displayed, profile):
    checks, records, failures = cost_rates(targets, displayed, profile)

    def location(row):
        return row["file"], row["sheet"], row["column"]

    counts = Counter({"pass": 0, "fail": 0, "refused": 0})
    counts.update(row["state"] for row in records)
    counts["columns"] = len(records)
    for field in ("columns", "pass", "fail", "refused"):
        selector = "one_cell_cos.records" + ("" if field == "columns" else f"[state={field}]")
        if vintage.cited_count(report[field], "report.record_count", selector) != counts[field]:
            raise ValueError(f"incorrect one_cell_cos {field} count")
    for name, expected in (("records", records), ("failing", failures)):
        rows = report[name]
        if not isinstance(rows, list) or len(rows) != len(expected):
            raise ValueError(f"incorrect one_cell_cos {name} population")
        for actual, original in zip(sorted(rows, key=location), sorted(expected, key=location), strict=True):
            if not same_json(actual, original):
                raise ValueError(f"incorrect one_cell_cos {name} at {location(original)}")
    return checks, dict(counts)


def check_derived(at, actual, values):
    if not isinstance(actual, list) or len(actual) != len(values):
        raise ValueError(f"incorrect derived count at {at}")
    for submitted, expected in zip(actual, values, strict=True):
        # JSON booleans compare equal to 0 and 1 in Python.
        if submitted != expected or isinstance(submitted["v"], bool):
            raise ValueError(f"incorrect {expected['name']} at {at}: expected {expected}, got {submitted}")


def check_arithmetic(payload, targets, displayed, profile):
    summary = payload["identity_ledger"]
    alternate = summary["alternate_construction"]
    if (summary["construction"] != "component_sum" or alternate["construction"] != "rounded_once"
            or alternate["scored"] is not False):
        raise ValueError("incorrect declared AISC construction")
    shares = {s["subject"]: Fraction(s["num"], s["den"]) for s in profile.get("share", [])}
    counts = Counter()
    states = Counter()
    for row in payload["instances"]:
        at, family = row["at"], row["family"]
        state, alt, values = aisc_result(targets[at, family], displayed, shares)
        if row["state"] != state or row["alternate_consistent"] is not alt or row["relaxation_only"] is not False:
            raise ValueError(f"incorrect {family} result at {at}: expected state {state}, "
                             f"alternate_consistent={alt}, relaxation_only=False")
        check_derived(at, row["cited"]["derived"], values)
        states[state] += 1
        if alt:
            counts["footing" if family.endswith("_footing") else "rate"] += 1
    for key, kind, selector in (
        ("footing_consistent", "footing", "kind=footing"),
        ("rate_consistent_of_declared_consistent", "rate", "kind=rate,state=i"),
    ):
        if vintage.cited_count(alternate[key], "ledger.instance_count",
                               f"instances[alternate_consistent=true,{selector}]") != counts[kind]:
            raise ValueError(f"incorrect alternate construction count for {kind}")
    if vintage.cited_count(summary["relaxation_only"], "ledger.instance_count",
                           "instances[relaxation_only=true]") != 0:
        raise ValueError("incorrect relaxation-only count")
    print("visible_aisc_states=" + json.dumps({k: states[k] for k in ("i", "ii", "iii", "iv", "v", "np")}))


def check_exception(item, row, profile):
    """Bind the separate exception projection to the already replayed row."""
    at = row["at"]
    cited = row["cited"]
    operands = cited["operands"]
    if not same_json(item["cited"], cited):
        raise ValueError(f"incorrect exception citations at {at}")
    if row["state"] == "iii":
        total, = (o for o in operands if o["role"] == "total")
        equations = {d["name"]: {k: v for k, v in d.items() if k != "name"} for d in cited["derived"]}
        residual = equations["residual"]["v"]
        lines = equations["component_sum"]["in"]
        amounts = {o["at"]: o["v"] for o in operands}
        flip = next((ref.split("!")[-1] for ref in lines if -2 * amounts[ref] == residual), None)
        certificate = dict(equations, printed={k: total[k] for k in ("at", "sha256", "v")},
                           total_cell=item["cell"], line_cells=[ref.split("!")[-1] for ref in lines],
                           sign_flip_witness=flip, alternate_consistent=row["alternate_consistent"])
        if item["label"] != "issuer_discrepancy" or not same_json(item["certificate"], certificate):
            raise ValueError(f"incorrect discrepancy certificate at {at}")
    elif row["state"] == "ii":
        rule, = (r for r in profile["reconstruction"] if
                 (r["table_file"], r["sheet"], r["subject"], r["family"]) ==
                 (item["file"], item["sheet"], item["subject"], item["family"]))
        component, = (o for o in operands if o["role"] == "component")
        if (rule["basis"] != "reconstructed" or item["label"] != "explained_reconstructed"
                or item["rule"] != rule["rule"]
                or item["detail"] != f"{rule['evidence_id']}: {component['at']}={component['v']}"):
            raise ValueError(f"incorrect reconstruction at {at}")
    else:
        roles = {o["role"] for o in operands}
        reason = ("region_outside_members" if "member_rate" in roles else
                  "reconstruction_not_applied" if "component" in roles else
                  "rate_outside_interval_at_stated_share" if "label_check" in roles else "rate_outside_interval")
        # FACT (fmine-public::name_missing_fact). A registered subject/family
        # overrides the general request, including any document known to decide it.
        rule = next((m for m in profile.get("missing_fact", [])
                     if (m["subject"], m["family"]) == (item["subject"], item["family"])), None)
        if rule:
            fact = f"{rule['text']} ({rule['evidence']})"
        elif reason == "region_outside_members":
            fact = ("each member's attributable cost of sales and ounces sold behind the region's figure, "
                    "including members that sold nothing or that the table does not print")
        elif reason == "rate_outside_interval_at_stated_share":
            fact = "the attributable cost of sales or ounces the issuer used"
        else:
            fact = "the numerator or denominator the issuer used for this rate"
        if (item["label"] != "undecidable_from_public_data" or item["reason_code"] != reason
                or item["missing_fact"] != fact or item["closing_document"] != (rule or {}).get("closing_document")):
            raise ValueError(f"incorrect undecidable rate explanation at {at}")


HIDDEN_SCOPE = "sheet not displayed to readers"


def check_hidden_aisc(hidden, targets, displayed, labels, hashes, profile):
    """DESIGN (bd-prmn.12). Replay the excluded sheets independently, even when no exceptions are reported."""
    if hidden["counted"] is not False or hidden["scope"] != HIDDEN_SCOPE:
        raise ValueError("hidden worksheets must remain outside the visible ledger")
    shares = {s["subject"]: Fraction(s["num"], s["den"]) for s in profile.get("share", [])}
    tables, records, states = set(), [], Counter()
    rows, exceptions = {}, {}
    if not isinstance(hidden["exceptions"], list):
        raise ValueError("incorrect hidden exceptions")
    for item in hidden["exceptions"]:
        at = f"{item['file']}:{item['sheet']}!{item['cell']}"
        if at in exceptions:
            raise ValueError(f"duplicate hidden exception at {at}")
        exceptions[at] = item
    for (at, family), target in targets.items():
        file, address = at.split(":", 1)
        sheet, cell = address.rsplit("!", 1)
        tables.add((file, sheet))
        subject, required, _ = target
        state, alternate, values = aisc_result(target, displayed, shares)
        records.append(dict(file=file, sheet=sheet, cell=cell, family=family, state=state))
        states[state] += 1
        row = dict(at=at, family=family, state=state, alternate_consistent=alternate)
        rows[at] = row
        item = exceptions.get(at)
        if (item is not None) != (state in ("ii", "iii", "iv")):
            raise ValueError(f"incorrect hidden exception membership at {at}")
        if state in ("np", "v"):
            row["cited"] = dict(operands=[], derived=[])
            continue
        operands = []
        for ref, role in required.elements():
            op = dict(at=ref, role=role, sha256=hashes[ref.split(":", 1)[0]])
            if role == "label_check":
                op["token"] = labels[ref]
            else:
                kind, value = region_census.operand({}, displayed, ref)
                if kind not in ("whole", "token"):
                    raise ValueError(f"no whole hidden amount at {ref}")
                op["v"] = value
            operands.append(op)
        if item is None:
            row["cited"] = dict(operands=operands, derived=values)
            continue
        if ((item["file"], item["sheet"], item["cell"]) != (file, sheet, cell)
                or item["scope"] != HIDDEN_SCOPE or item["subject"] != subject or item["sha256"] != hashes[file]
                or item["family"] != family or item["state"] != state
                or item["source"] != "issuer" or item["evidence"] != "Assertion"):
            raise ValueError(f"incorrect hidden exception metadata at {at}")
        derived = item["cited"]["derived"]
        check_derived(at, derived, values)
        row["cited"] = dict(operands=operands, derived=derived)
        check_exception(item, row, profile)
    if exceptions.keys() - rows.keys():
        raise ValueError("unexpected hidden AISC exception")
    expected = dict(tables=[dict(file=f, sheet=s) for f, s in tables], records=records,
                    unregistered_header_records=[], table_refusal_records=[])
    for field, selector in (("aisc_tables", "tables"), ("instances", "records"),
                            ("unregistered_headers", "unregistered_header_records"),
                            ("table_refusals", "table_refusal_records")):
        original = expected[selector]
        if (vintage.cited_count(hidden[field], "report.record_count", "hidden_scope." + selector) != len(original)
                or not isinstance(hidden[selector], list)
                or Counter(json.dumps(x, sort_keys=True) for x in hidden[selector])
                != Counter(json.dumps(x, sort_keys=True) for x in original)):
            raise ValueError(f"incorrect hidden AISC {selector}")
    counts = {s: states[s] for s in ("i", "ii", "iii", "iv", "v", "np")}
    if (hidden["by_state"].keys() != counts.keys() or any(
            vintage.cited_count(hidden["by_state"][s], "report.record_count",
                                f"hidden_scope.records[state={s}]") != n for s, n in counts.items())):
        raise ValueError("incorrect hidden AISC state counts")
    summary = dict(counted=False, tables=len(tables), instances=len(records), by_state=counts)
    return summary, rows, exceptions


def check_operands(payload, claims, stored, displayed, aisc_files, labels, difference):
    sources = {r["file"]: r["sha256"] for r in payload["sources"]}
    operands = checked = 0
    for instance in payload["instances"]:
        for operand in instance["cited"]["operands"]:
            at = operand["at"]
            file = at.split(":", 1)[0]
            if file not in sources or sources[file] != operand["sha256"]:
                difference("incorrect operand source", at, sources.get(file), sources.get(file), operand["sha256"])
                continue
            actual = {k: operand[k] for k in ("v", "blank", "token", "unrounded") if k in operand}
            if operand["role"] == "label_check":
                if "claim_id" in operand or at in claims:
                    raise ValueError(f"unexpected keyed label operand {at}")
                if at not in stored and actual.keys() == {"token"} and isinstance(actual["token"], str):
                    if labels.get(at) != actual["token"]:
                        difference("incorrect operand label", at, operand["sha256"], labels.get(at), actual["token"])
                    continue
            else:
                claim = claims.get(at)
                if claim is None or (claim["claim_id"], claim["sha256"]) != (operand["claim_id"], operand["sha256"]):
                    raise ValueError(f"missing or inconsistent keyed operand {at}")
                if file in aisc_files:
                    operands += 1
            # DESIGN (bd-272.9). A zero-format dash retains its raw zero even where the Claim stays Nil.
            kind, text = displayed.get(at, (None, None))
            if kind == "shown" and re.fullmatch(r"-?[0-9]+", text):
                amount = int(text)
            elif kind == "token" and Decimal(stored[at]).is_zero():
                amount = 0
            else:
                raise ValueError(f"no whole displayed amount for operand {at}")
            if type(actual.get("v")) is not int or actual != {"v": amount}:
                difference("incorrect operand amount", at, operand["sha256"], {"v": amount}, actual)
            checked += 1
    return operands, checked


def check_claims(rows, payload, cells, stored, displayed, aisc_files, statuses=(), *, labels=None):
    claims = payload["public_claims"]["cells"]
    by_locator = {claim["at"]: claim for claim in claims}
    ids = {claim.get("claim_id") for claim in claims}
    if (len(by_locator) != len(claims) or len(ids) != len(claims)
            or not all(isinstance(i, str) and i.strip() for i in ids)):
        raise ValueError("duplicate Claim locator or missing or duplicate identifier")
    mine_claims = set()
    errors = []

    def difference(reason, at, sha256, expected, actual):
        errors.append(f"{reason} for {at}")
        print(json.dumps({"stage": "mine_stats_claim_difference", "reason": reason,
                          "at": at, "sha256": sha256, "expected": expected, "actual": actual},
                         ensure_ascii=False, default=str))

    for at, claim in by_locator.items():
        file = at.split(":", 1)[0]
        if file not in aisc_files:
            mine_claims.add(at)
            continue
        sha256, vintage = aisc_files[file]
        source = {"issuer": "barrick", "sha256": sha256, "vintage": vintage}
        actual = {k: claim.get(k) for k in source}
        if actual != source:
            difference("incorrect AISC Claim source", at, sha256, source, actual)
        if at not in stored:
            difference("no visible numeric AISC cell", at, sha256, None, claim.get("value"))
            continue
        record = status_record({"site": claim["subject"], "period": claim["period"]}, statuses)
        expected = number_value(stored[at], displayed[at], numeric_status(record))
        if claim.get("value") != expected:
            difference("incorrect AISC Claim value", at, sha256, expected, claim.get("value"))
    for at in sorted(mine_claims - cells.keys()):
        claim = by_locator[at]
        difference("extra Claim", at, claim.get("sha256"), None, claim.get("value"))
    kinds = Counter()
    display_counts = Counter()
    display_mismatches = 0
    for row in rows:
        at = locator(row)
        key, status = cells[at]
        sha256 = key["sha256"]
        raw = row["value"]
        if raw is None:
            expected = {"kind": "missing"}
        elif isinstance(raw, str):
            expected = ({"kind": "nil", "reason": "unknown", "token": raw} if raw.strip() == "—"
                        else {"kind": "not_applicable", "token": raw})
        else:
            expected = number_value(stored[at], displayed[at], status)
        if at not in by_locator:
            difference("missing Claim", at, sha256, expected, None)
            continue
        claim = by_locator[at]
        numeric = expected["kind"] == "number"
        key = dict(key, evidence="issuer_assertion" if numeric else "assumed",
                   knowledge="known" if numeric else "unknown")
        wrong = {k: v for k, v in key.items()
                 if k not in claim or claim[k] != v or type(claim[k]) is not type(v)}
        if wrong:
            reason = "incorrect Claim scope" if "scope" in wrong else "incorrect Claim key"
            difference(reason, at, sha256, wrong, {k: claim[k] for k in wrong if k in claim})
        value = claim.get("value")
        if not isinstance(value, dict):
            difference("incorrect Claim value", at, sha256, expected, value)
            continue
        # W1 reads binary floats. The stored comparison uses the exact OOXML decimal.
        matches = value.get("kind") == expected["kind"]
        if expected["kind"] == "number":
            matches = (matches and same_decimal(value.get("stored"), expected["stored"])
                       and "under_status" in value and value["under_status"] == expected["under_status"])
            shown = {k: expected[k] for k in ("displayed", "display_refusal")}
            actual = {k: value[k] for k in shown if k in value}
            display_counts[displayed[at][0]] += 1
            if actual != shown:
                display_mismatches += 1
                print(json.dumps({
                    "stage": "mine_stats_display_difference",
                    "at": at,
                    "sha256": sha256,
                    "expected": shown,
                    "actual": actual,
                }, ensure_ascii=False, default=str))
        elif raw == 0 and status:
            matches = (matches and value.get("reason") == status
                       and same_decimal(value.get("token"), expected["token"]))
        else:
            matches = value == expected
        if not matches:
            difference("incorrect Claim value", at, sha256, expected, value)
        else:
            kinds[expected["kind"]] += 1
    display_summary = {
        "checked": sum(display_counts.values()),
        "shown": display_counts["shown"],
        "token": display_counts["token"],
        "refused": display_counts["refused"],
        "mismatched": display_mismatches,
    }
    print("mine_stats_display=" + json.dumps(display_summary, sort_keys=True))
    claim_errors = len(errors)
    operands, checked = check_operands(payload, by_locator, stored, displayed, aisc_files, labels or {}, difference)
    if errors:
        raise ValueError(f"{errors[0]} ({claim_errors} Claim differences, "
                         f"{display_mismatches} additional display differences, "
                         f"{len(errors) - claim_errors} operand differences)")
    if display_mismatches:
        raise SystemExit(1)
    print(f"visible_operand_amounts={checked}")
    print(f"mine_stats_claims={len(mine_claims)} aisc_operand_references={operands}")
    print("mine_stats_value_kinds=" + json.dumps(kinds, sort_keys=True))
    return by_locator


def check_sources(payload, profile, through):
    last = max(r["quarter"] for r in profile["source"] if r["kind"] == "mine_stats")
    if (last if payload["through"] is None else payload["through"]) != through:
        raise ValueError("receipt cutoff differs from the independent extraction")
    expected = {r["file"]: (r["kind"], r["quarter"], r["sha256"], r["bytes"])
                for r in profile["source"] if r["quarter"] <= through}
    sources = payload.get("sources")
    if not isinstance(sources, list) or not all(isinstance(r, dict) for r in sources):
        raise ValueError("receipt sources must be a list of workbook records")
    if any(type(r.get("bytes")) is int for r in sources):
        raise ValueError("receipt sources have uncited byte counts. Use a current assure public receipt "
                         "for this comparison or the archived replay for historical counts.")
    actual = {r["file"]: (r["kind"], r["quarter"], r["sha256"], vintage.source_count(r, "bytes", True))
              for r in sources}
    if len(actual) != len(sources) or actual != expected:
        raise ValueError("receipt sources differ from the registered workbook set")
    return {file: (row[2], row[1]) for file, row in expected.items() if row[0] == "aisc_reconciliation"}


def check_census(payload, censuses):
    # DESIGN. Compare files before totals so equal and opposite errors cannot cancel.
    for source in payload["sources"]:
        file = source["file"]
        expected, size = censuses[file]
        equal, _ = vintage.census_matches(expected, source, True, size)
        if not equal:
            raise ValueError(f"cited counts or numeric digest differ from the independent census for {file}")
    if not vintage.cited_census(payload) or not vintage.extraction_totals_match(payload, "known-file"):
        raise ValueError("incorrect or uncited workbook extraction totals")
    print(f"verified_workbooks={len(censuses)} numeric_cells={sum(c['numeric'] for c, _ in censuses.values())}")


def assurance_payload(receipt):
    payload = receipt["payload"]
    if (receipt["schema_version"] != "fmine.env.v1" or receipt["verb"] != "assure public"
            or receipt["status"] != "ok" or receipt["refusal"] is not None
            or type(receipt["exit_code"]) is not int or receipt["exit_code"] != 0
            or not vintage.no_authority(receipt.get("flags"))
            or payload["issuer"] != "barrick" or payload["lane"] != "public"):
        raise ValueError("expected a successful Barrick public assurance receipt")
    return payload


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("profile", "workbook_dir", "extract"):
        parser.add_argument(name, type=Path)
    parser.add_argument("assurance", type=Path, nargs="?")
    parser.add_argument("--site-quarters", type=Path,
                        help="create a new population file without ASSURANCE, or verify it before comparison")
    parser.add_argument("--site-checks", type=Path,
                        help="write supplemental strip, grade, unit cost and recovery checks to a new JSON file")
    args = parser.parse_args()
    if args.site_checks and not args.assurance:
        parser.error("--site-checks requires ASSURANCE")
    if not args.assurance and not args.site_quarters:
        parser.error("provide ASSURANCE or --site-quarters")
    compare(args.profile, args.workbook_dir, args.extract, args.assurance,
            site_path=args.site_quarters, checks_path=args.site_checks)


def original_site_pairs(profile, directory, identities, targets, displayed):
    """DESIGN. Freeze gold comparisons and copper exclusions before reading the receipt."""
    sources, releases, physical, aisc, issues = waterfall.read_endpoints(profile, directory)
    if issues:
        raise ValueError(f"missing original AISC sheet: {issues[0]}")
    # E860. Use operating NCI only for COS/oz, unlike the historical E877 share census.
    bad = defaultdict(list)
    shares = {s["subject"]: Fraction(s["num"], s["den"]) for s in profile.get("share", [])}
    sources_by_file = {s["file"]: s["quarter"] for s in sources.values()}
    for (at, family), target in targets.items():
        subject, citations, _ = target
        file, sheet = at.split("!", 1)[0].split(":", 1)
        endpoint = aisc.get(sources_by_file[file], {}).get(subject)
        if not endpoint or endpoint["table"][:2] != (file, sheet):
            continue
        state = aisc_result(target, displayed, shares)[0]
        if state in ("iii", "v"):
            chosen = {v["at"] for v in [endpoint["C"], endpoint["Q"], endpoint["P"],
                                        *endpoint["components"], *endpoint["frontier"]]}
            if any(ref in chosen for ref, _ in citations):
                bad[(*endpoint["table"], subject)].append(dict(family=family, state=state))
    with localcontext() as ctx:
        ctx.prec = 80
        pairs = waterfall.compare_pairs(profile, sources, releases, physical, aisc, bad, identities)
    gold, copper = {}, {}
    for pair in pairs:
        subject, start, end = key = pair["subject"], pair["from"], pair["to"]
        if pair["scope"] == "gold_site":
            gold[key] = pair
        elif pair["scope"] == "copper":
            headers = [physical[q][subject]["physical_header"] for q in (start, end)]
            copper[key] = sorted((dict(at=h["at"].rsplit("!", 1)[0] + "!A1", sha256=h["sha256"])
                                  for h in headers), key=lambda h: h["at"])
    return gold, copper


def gold_effects(pair, claims, context, cost_inputs, ounces):
    endpoints = pair["endpoints"]
    if pair["kind"] == "lmdi":
        factors = {"cost": ("C", []), "tonnes": ("T", ["T"]), "grade": ("g", ["g"]),
                   "recovery": ("R", ["R"]), "balance": ("B", waterfall.FIELDS),
                   "sales_timing": ("S", ["produced"])}
        for name, (factor, deps) in factors.items():
            refs = {e["physical"]["factors"][k]["at"] for k in deps for e in endpoints}
            box = pair["intervals"][factor]
            yield (name, "waterfall.lmdi." + name, pair["lmdi"]["bars"][factor],
                   (box["lower"], box["upper"]), cost_inputs | refs)
    else:
        ranges = waterfall.additive_ranges(endpoints)
        for line, value in pair["fallback"]["line_bars"].items():
            refs = {c["at"] for e in endpoints for c in e["aisc"]["frontier"] if c["line"] == line}
            names = {f"{claims[ref]['line']}#{claims[ref]['occurrence']}" for ref in refs}
            if len(refs) != 2 or len(names) != 1:
                raise ValueError(f"unmatched cost line {line}")
            name = names.pop() if line.startswith("block2:") else "total_cash_costs_aggregate"
            yield "line:" + name, "waterfall.additive.line", value, ranges[line], context | ounces | refs
        yield "volume", "waterfall.additive.volume", pair["fallback"]["volume_effect"], ranges["volume"], cost_inputs


def check_gold_pair(row, pair, claims):
    """Validate signed effects and their evidence. Render only independently checked quantities."""
    def require(test, field):
        if not test:
            raise ValueError(f"incorrect gold AISC {field} for {pair['subject']} {pair['from']} to {pair['to']}")

    def close(value, reference, tolerance=1e-9):
        return (type(value) in (int, Decimal, float) and math.isfinite(value)
                and abs(float(value) - float(reference)) <= tolerance)

    def check_value(item, value, rule, refs):
        require(item["rule"] == rule and item["rules_version"] == "m0-waterfall/1"
                and item["in"] == sorted(refs) and close(item["v"], value), rule)
        if rule != "waterfall.closure":
            require(item["exact"] == (str(value) if isinstance(value, Fraction) else None), rule + " exact")

    require(row["kind"] == pair["kind"], "method")
    endpoints = pair["endpoints"]
    case = dict(category=pair["kind"], subject=pair["subject"], period=pair["to"], start=pair["from"],
                line="AISC per ounce sold", observations=[], effects=[], reasons=pair["reasons"])
    context, inputs, ounces, printed = {}, set(), set(), set()
    stopped = False
    for position, e in enumerate(endpoints):
        a, physical = e["aisc"], e["physical"]
        refs = [v for _, v in e["summary_share"]]
        selected = set()
        if physical:
            header = physical["physical_header"]
            context[header["at"].split("!")[0] + "!A1"] = header["sha256"]
            selected.update(v["at"] for v in physical["factors"].values() if "at" in v)
        if a:
            context[a["title"]["at"]] = a["title"]["sha256"]
            refs.extend([a["title"], a["ounces_label"]])
            selected.update(v["at"] for v in [a["C"], a["P"], a["Q"], *a["components"], *a["frontier"]])
            ounces.add(a["Q"]["at"])
            printed.add(a["P"]["at"])
        # Both titles are inventoried up front. The first unsupported endpoint stops Claim selection.
        if not stopped and not e["basis_issue"]:
            context.update({v["at"]: v["sha256"] for v in refs})
            inputs.update(selected)
        stopped = stopped or bool(e["basis_issue"] or e["consistency_issues"])
        refs = {v["at"] for v in refs}
        if physical:
            refs.add(header["at"])
            for issue in e["consistency_issues"]:
                for ref in issue.get("operands", []):
                    if ref.startswith(e["release"] + ":"):
                        refs.add(header["at"].split(":")[0] + ":" + ref.split(":", 1)[1])
        obs = dict(period=e["release"], vintage=e["release"])
        case["observations"].append(obs)
        if pair["kind"] != "refused":
            refs.update(selected)
            obs.update(at=a["P"]["at"], shown=a["P"]["displayed"], cost=a["C"]["displayed"],
                       cost_at=a["C"]["at"], sold=a["Q"]["displayed"], sold_at=a["Q"]["at"],
                       computed=float(pair["rates"]["computed"][position]),
                       gap=float(pair["rates"]["endpoint_gaps"][position]),
                       share=str(physical["share"]), factors={k: v["displayed"] or v["stored"]
                                                             for k, v in physical["factors"].items()})
        obs["inputs"] = [dict(at=ref) for ref in sorted(refs)]

    actual = [v["at"] for v in row["inputs"]]
    require(actual == sorted(inputs) and
            all(same_json(v, claims[v["at"]]) for v in row["inputs"]), "input Claims")
    require(row["context"] == [dict(at=k, sha256=context[k]) for k in sorted(context)], "context")
    if pair["kind"] == "refused":
        basis = pair["reasons"][0].endswith((":physical_share_unprinted", ":summary_and_physical_share_not_confirmed"))
        code = "FMINE-REF-105" if basis else "FMINE-REF-104"
        require(row["refusal"]["code"] == code and row["reason"] == row["refusal"]["what"]
                and row["bars"] == [] and row["printed_rate_gap"] is None
                and not any(k in row for k in ("aisc_0", "aisc_1", "total_delta", "closure_residual",
                                               "printed_aisc_0", "printed_aisc_1", "printed_rate_gap_0",
                                               "printed_rate_gap_1")), "refusal")
        case["code"] = code
        return case

    require(row["refusal"] is None and (row["reason"] is None) == (pair["kind"] == "lmdi"), "evidence")
    rate_refs = ounces | printed | {e["aisc"]["C"]["at"] for e in endpoints}
    rates = pair["rates"]
    expected = dict(total_delta=rates["delta"], printed_rate_gap=rates["gap"])
    for i in (0, 1):
        for field, key in (("aisc", "computed"), ("printed_aisc", "printed"), ("printed_rate_gap", "endpoint_gaps")):
            expected[f"{field}_{i}"] = rates[key][i]
    for field, value in expected.items():
        check_value(row[field], value, "waterfall.rate_reconciliation", rate_refs)
    case.update(delta=float(rates["delta"]), gap=float(rates["gap"]),
                printed=float(rates["printed"][1] - rates["printed"][0]))
    if control := pair.get("grade_control"):
        case["grade_shift"] = float(control["grade_shift"])
    cost_inputs = set(context) | ounces | {ref for ref in inputs if claims[ref]["unit"] == "usd_m"}
    bars = {v["id"]: v for v in row["bars"]}
    combined = set(rate_refs)
    for name, rule, value, (low, high), refs in gold_effects(pair, claims, set(context), cost_inputs, ounces):
        require(name in bars, "missing effect " + name)
        bar = bars.pop(name)
        check_value(bar, value, rule, refs)
        lo, hi = bar["interval"]
        uncertain = low <= 0 <= high
        # DESIGN. Allow sub-millionth USD/oz outward float error only. Recompute the sign independently.
        require(bar["point_kind"] == "midpoint" and close(lo, low, 1e-7) and close(hi, high, 1e-7)
                and lo <= low and hi >= high and lo <= bar["v"] <= hi
                and bar["sign_not_determined"] is uncertain and (lo <= 0 <= hi) == uncertain, name + " rounding")
        case["effects"].append(dict(name=name, v=float(value), lo=float(lo), hi=float(hi),
                                    uncertain=uncertain, rule=rule, refs=sorted(refs)))
        combined.update(refs)
    require(not bars and len(row["bars"]) == len(case["effects"]), "effect population")
    check_value(row["closure_residual"], 0, "waterfall.closure", combined)
    return case


def check_gold_bridges(report, expected, claims, copper):
    if (report["schema"] != "fmine.waterfall.v1" or report["rules_version"] != "m0-waterfall/1"
            or report["descriptive_only"] is not True or report["identifying"] is not False
            or report["interpretation"] != "non_identifying"):
        raise ValueError("incorrect gold AISC interpretation")
    # Only gold site arithmetic is independently replayed. Recount the entire envelope so
    # aggregate totals cannot contradict the included rows or hide a change of scope.
    counts = dict.fromkeys(("pairs", "bars", "sign_not_determined", "lmdi", "additive_fallback", "refused",
                            "company_pairs", "region_pairs", "gold_site_pairs", "copper_site_pairs"), 0)
    pending = set(copper)
    for row in report["pairs"]:
        key = row["subject"], row["from"], row["to"]
        if row["scope"] == "copper_site" or key in copper:
            # E878. Both original titles support the metal exclusion. No gold rate can follow it.
            refusal = row.get("refusal")
            if (row["scope"] != "copper_site" or key not in pending or row["kind"] != "refused"
                    or row.get("context") != copper[key] or row.get("inputs") != []
                    or not isinstance(refusal, dict) or refusal.get("code") != "FMINE-REF-105"
                    or not isinstance(row.get("reason"), str) or row["reason"] != refusal.get("what")
                    or "copper_site:" not in row["reason"] or row.get("bars") != []
                    or row.get("printed_rate_gap", False) is not None
                    or set(row) - {"subject", "from", "to", "scope", "kind", "reason", "refusal",
                                   "inputs", "context", "bars", "printed_rate_gap"}):
                raise ValueError(f"incorrect copper exclusion for {key}")
            pending.remove(key)
        counts["pairs"] += 1
        counts[row["scope"] + "_pairs"] += 1
        counts[row["kind"]] += 1
        counts["bars"] += len(row["bars"])
        counts["sign_not_determined"] += sum(b["sign_not_determined"] is True for b in row["bars"])
    if pending:
        raise ValueError(f"missing copper exclusion for {min(pending)}")
    if not same_json(counts, report["counts"]):
        raise ValueError("incorrect waterfall totals")
    rows = [r for r in report["pairs"] if r["scope"] == "gold_site"
            or (r["subject"], r["from"], r["to"]) in expected]
    by_key = {(r["subject"], r["from"], r["to"]): r for r in rows}
    if any(r["scope"] != "gold_site" for r in rows) or len(by_key) != len(rows) or by_key.keys() != expected.keys():
        raise ValueError("incorrect gold AISC comparison population")
    cases = [check_gold_pair(by_key[key], pair, claims) for key, pair in expected.items()]
    effects = [effect for case in cases for effect in case["effects"]]
    counts = Counter(case["category"] for case in cases)
    return cases, dict(pairs=len(cases), bars=len(effects), sign_not_determined=sum(e["uncertain"] for e in effects),
                       lmdi=counts["lmdi"], additive_fallback=counts["additive_fallback"], refused=counts["refused"])


def compare(profile_path, workbook_dir, extract, assurance, *, site_path=None, checks_path=None,
            registered=False, through_cut=None, expected_digest=None, report_digest=None, cell=None, review=False):
    profile = tomllib.loads(profile_path.read_text(encoding="utf-8"))
    rows = read_json(extract)
    through = max((release(r) for r in rows), default="")
    if registered and through != (through_cut or max(r["quarter"] for r in profile["source"])):
        raise ValueError("independent extraction does not reach the requested release")
    sources = {}
    displayed = {}
    stored = {}
    labels, targets, censuses = {}, {}, {}
    share_labels, keys = {}, {}
    hidden_targets, hidden_keys, hidden_display, hidden_labels = {}, {}, {}, {}
    tables = 0
    kinds = {"mine_stats", "aisc_reconciliation"} if assurance or registered else {"mine_stats"}
    # Read the same-release QTD ownership labels before the AISC sheets that cite them.
    for source in sorted(profile["source"], key=lambda item: item["kind"] != "mine_stats"):
        quarter = source["quarter"]
        if quarter > through or source["kind"] not in kinds:
            continue
        file = source["file"]
        cells = {}
        raw = {}
        workbook = workbook_dir / file
        result = read_displayed(workbook, False, cells, stored=raw)
        if result["sha256"] != source["sha256"] or workbook.stat().st_size != source["bytes"]:
            raise SystemExit(f"unregistered bytes for {workbook}")
        if source["kind"] == "mine_stats":
            sources[file] = source["sha256"], quarter
        if assurance or registered:
            data = workbook.read_bytes()
            if hashlib.sha256(data).hexdigest() != source["sha256"]:
                raise ValueError(f"workbook changed before reading labels for {file}")
            censuses[file] = fidelity.read(io.BytesIO(data)), len(data)
            book = xl.load(io.BytesIO(data))
            visible = xl.visible(io.BytesIO(data))
            for sheet in visible:
                prefix = f"{file}:{sheet}!"
                labels.update({prefix + ref: val for ref, val in book[sheet].items() if (sheet, ref) not in raw})
                if source["kind"] == "mine_stats" and sheet == "QTD":
                    for share in profile["share"]:
                        subject = share["subject"]
                        hits = share_census.find_label(book[sheet], subject)
                        if len(hits) == 1 and hits[0][1] == Fraction(share["num"], share["den"]):
                            share_labels[quarter, subject] = prefix + hits[0][0]
                if source["kind"] == "aisc_reconciliation":
                    shown = {ref: value for (name, ref), value in cells.items() if name == sheet}
                    if found := aisc_targets(prefix, book[sheet], shown, quarter, profile, share_labels, keys=keys):
                        tables += 1
                        targets.update(found)
            if source["kind"] == "aisc_reconciliation":
                # E821. Keep hidden sheets out of visible Claims, histories and K.4 counts.
                for sheet in sorted(book.keys() - set(visible)):
                    prefix = f"{file}:{sheet}!"
                    shown = region_census.sheet_displayed(io.BytesIO(data), sheet)
                    found = aisc_targets(prefix, book[sheet], shown, quarter, profile, share_labels, keys=hidden_keys)
                    if not found:
                        continue
                    hidden_targets.update(found)
                    unpublished = {location for _, required, absent in found.values() if absent
                                   for location, _ in required}
                    for ref, text in book[sheet].items():
                        at = prefix + ref
                        if ref not in shown:
                            hidden_labels[at] = text
                            continue
                        if shown[ref][0] == "token" and not Decimal(text).is_zero():
                            raise ValueError(f"nonzero hidden value formatted as a token at {at}")
                        hidden_display[at] = shown[ref]
                        if at in hidden_keys:
                            status = "not_published" if at in unpublished else None
                            hidden_keys[at]["value"] = number_value(text, shown[ref], status)
        displayed.update({f"{file}:{sheet}!{cell}": value for (sheet, cell), value in cells.items()})
        stored.update({f"{file}:{sheet}!{cell}": value for (sheet, cell), value in raw.items()})
    if not sources or {locator(row).split(":", 1)[0] for row in rows} != set(sources):
        raise SystemExit("independent extraction does not cover the registered file set")
    cells, population = independent_cells(rows, profile, sources, stored)
    site_quarters(population, displayed, site_path, assurance is not None)
    if not assurance and not registered:
        return
    expected = expected_pairs(rows, profile, displayed)
    files = {quarter: file for file, (_, quarter) in sources.items()}
    identities = mine_identities(workbook_dir, sources, profile_path, profile)
    result = {}
    if registered:
        # E451–E452. The first two releases contain only Mine Stats. Every registered
        # cost workbook from Q3 2024 onward must contribute visible identities.
        cost_files = censuses.keys() - sources.keys()
        if {at.split(":", 1)[0] for at, _ in targets} != cost_files or any(at not in keys for at, _ in targets):
            raise ValueError("no unique visible AISC population")
        # DESIGN. Compare the two independent reads before opening any candidate bytes.
        scoped = dict(profile, source=[r for r in profile["source"] if r["quarter"] <= through])
        gold, copper = original_site_pairs(scoped, workbook_dir, identities, targets, displayed)
        population_bytes = json.dumps([through_cut, scoped, censuses, rows, keys], sort_keys=True, allow_nan=False,
                                      separators=(",", ":")).encode()
        digest = hashlib.sha256(population_bytes).hexdigest()
        if expected_digest is not None and digest != expected_digest:
            raise ValueError("workbook population changed since the pre-run read")
        result = dict(population_sha256=digest, through=through_cut, workbooks=len(censuses),
                      numeric_cells=sum(c["numeric"] for c, _ in censuses.values()),
                      mine_stats_claims=len(cells), mine_stats_identities=len(identities),
                      mine_stats_comparisons=len(expected), aisc_targets=len(targets), aisc_claims=len(keys))
    if not assurance:
        return result
    data = assurance.read_bytes()
    result["report_sha256"] = hashlib.sha256(data).hexdigest()
    if report_digest is not None and result["report_sha256"] != report_digest:
        raise ValueError("receipt differs from measured command output")
    payload = assurance_payload(json.loads(data.decode("utf-8"), parse_float=Decimal,
                                           object_pairs_hook=vintage.unique_fields))
    del data
    if registered and payload["through"] != through_cut:
        raise ValueError("receipt cutoff differs from the requested release")
    aisc_files = check_sources(payload, profile, through)
    check_census(payload, censuses)
    ledger = payload["cross_vintage_ledger"]["mine_stats"]
    claims = check_claims(rows, payload, cells, stored, displayed, aisc_files,
                          profile["subject_status"], labels=labels)
    check_targets(payload["instances"], targets, claims)
    check_aisc_keys(keys, claims)
    if extra := claims.keys() - cells.keys() - keys.keys():
        raise ValueError(f"unexpected AISC Claim at {min(extra)}")
    check_arithmetic(payload, targets, displayed, profile)
    hashes = {r["file"]: r["sha256"] for r in payload["sources"]}
    result["hidden_aisc"], hidden_rows, hidden_exceptions = check_hidden_aisc(
        payload["hidden_scope"], hidden_targets, hidden_display, labels | hidden_labels, hashes, profile)
    aisc_ledger = payload["cross_vintage_ledger"]["aisc"]
    reprints = aisc_reprints(keys, claims, aisc_files, aisc_ledger)
    aisc_counts = check_pair_totals("aisc", aisc_ledger, reprints)
    result["aisc_comparisons"] = len(reprints)
    result["aisc_non_numeric_comparisons"] = aisc_counts["non_numeric_comparison"]
    if aisc_files and not targets:
        raise ValueError("no visible identity tables in the registered AISC sources")
    summary = payload["identity_ledger"]
    if (not vintage.count_value(summary["aisc_tables"]) or summary["aisc_tables"] != tables
            or not isinstance(summary["instances"], dict)):
        raise ValueError("incorrect visible AISC table count or uncited instance count")
    vintage.visible_ledger_counts(payload, "known-file")
    exceptions, _, _ = vintage.visible_identity_details(
        payload, {file: digest for file, (digest, _) in aisc_files.items()}, "known-file")
    instances = {(i["at"], i["family"]): i for i in payload["instances"]}
    by_cell = {}
    for exception in exceptions:
        at = f"{exception['file']}:{exception['sheet']}!{exception['cell']}"
        if exception["subject"] != claims[at]["subject"]:
            raise ValueError(f"incorrect exception subject at {at}")
        check_exception(exception, instances[at, exception["family"]], profile)
        by_cell[at] = exception
    if registered:
        bridges, result["gold_aisc"] = check_gold_bridges(payload["waterfall"], gold, claims, copper)
        cost_checks, result["one_cell_cos"] = check_cost_rates(payload["one_cell_cos"], targets, displayed, profile)
        reasons = {at: (e["label"], e["reason_code"] if e["state"] == "iv" else None)
                   for at, e in by_cell.items()}
        histories = check_histories(payload, claims, reprints, reasons)
        result["aisc_first_registered"] = len(histories)
    print(f"visible_aisc_tables={tables} identity_targets={len(targets)}")
    check_mine_identities(payload["mine_stats_ledger"], identities, files)
    failures = check_mine_components(payload["mine_stats_ledger"], identities)
    check_mine_exceptions(payload["mine_stats_ledger"], identities)
    actual = receipt_pairs(ledger, sources, claims)
    missing = expected.keys() - actual.keys()
    extra = actual.keys() - expected.keys()
    mismatches = {pair for pair in expected.keys() & actual.keys() if expected[pair] != actual[pair]}
    print(f"workbooks={len(sources)} cells={len(rows)} expected={len(expected)} actual={len(actual)}")
    print(f"missing={len(missing)} extra={len(extra)} mismatched={len(mismatches)}")
    if missing or extra or mismatches:
        for name, pairs in (("missing", missing), ("extra", extra), ("mismatched", mismatches)):
            for pair in sorted(pairs)[:8]:
                print(name, *pair, expected.get(pair), actual.get(pair))
        raise SystemExit(1)
    counts = check_pair_totals("mine_stats", ledger, expected)
    region = None
    if registered:
        for entry in ledger["entries"]:
            if entry["exclusion"] == "region_map":
                current = claims[entry["current"][0]["at"]]
                region = regional_note(entry, current, profile, labels, sources)
    args_coverage = population, identities, files, expected, displayed
    anchors, _ = site_coverage(*args_coverage, anchors=True)
    participation, uncovered = site_coverage(*args_coverage, anchors=False)
    print("mine_stats_site_quarter_anchor_coverage=" + json.dumps(anchors, sort_keys=True))
    print("mine_stats_site_quarter_participating_coverage=" + json.dumps(participation, sort_keys=True))
    if checks_path:
        report = site_checks(cells, displayed, labels, claims, uncovered)
        data = json.dumps(report, sort_keys=True, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
        with checks_path.open("x", encoding="utf-8") as output:
            output.write(data + "\n")
        print("mine_stats_conditional_site_checks=" + json.dumps(report["summary"], sort_keys=True))
    for name, count in sorted(counts.items()):
        print(f"{name}={count}")
    print(f"token_changes={sum(reason == 'token' for _, _, reason, _ in expected.values())}")
    print(f"glyph_changes={sum(glyph for _, _, _, glyph in expected.values())}")
    if review and not registered:
        raise ValueError("an offline review requires registered originals")
    if review or (registered and cell in cells):
        linked = mine_conflicts(failures, identities, files, claims)
    if review or cell in hidden_keys:
        hidden_costs, _, _ = cost_rates(hidden_targets, hidden_display, profile)
    if review:
        cases = review_cases(claims, expected, histories, instances, by_cell, cost_checks)
        cases.extend(linked)
        # Each hidden appearance stands alone. It cannot establish first publication or a restatement.
        single = {at: dict(family=e["family"], subject=e["subject"], period=hidden_keys[at]["period"],
                           sequence=[hidden_rows[at]], steps=[]) for at, e in hidden_exceptions.items()}
        excluded = review_cases(hidden_keys, {}, single, {(at, r["family"]): r for at, r in hidden_rows.items()},
                                hidden_exceptions, hidden_costs)
        copper_exclusions = [dict(subject=subject, start=start, end=end, titles=titles)
                             for (subject, start, end), titles in sorted(copper.items())]
        result["review"] = dict(cases=cases, latest=through, region=region, copper_exclusions=copper_exclusions,
                                components=payload["mine_stats_ledger"]["components"],
                                sources=hashes, excluded=excluded, bridges=bridges)
    if cell is not None:
        if registered and cell in cells:
            # A member of a failed system need not fail an individual test or be in a minimum set.
            ref = claims[cell]["vintage"] + ":" + cell.split(":", 1)[1]
            related = []
            for row in identities:
                if ref not in row["cells"]:
                    continue
                anchor_quarter, address = row["anchor"].split(":", 1)
                file = files[anchor_quarter]
                related.append(dict(family=row["family"], state=row["state"], reason=row["reason"],
                                    anchor=file + ":" + address, sha256=sources[file][0]))
            conflict = next((c for c in linked if any(o["at"] == cell for o in c["observations"])), None)
            result["target"] = dict(cells[cell][0], at=cell, value=claims[cell]["value"],
                                    evidence=claims[cell]["evidence"], knowledge=claims[cell]["knowledge"],
                                    identities=related, linked_conflict=conflict)
            if review and conflict:
                result["review"]["selected_component"] = conflict["component"]
            return result
        if cell in hidden_keys:
            item = hidden_rows.get(cell)
            numeric = hidden_keys[cell]["value"]["kind"] == "number"
            result["target"] = dict(hidden_keys[cell], at=cell, sha256=hashes[cell.split(":", 1)[0]],
                                    worksheet_scope=HIDDEN_SCOPE, counted=False, family=None, state=None, operands=[],
                                    knowledge="known" if numeric else "unknown",
                                    evidence="issuer_assertion" if numeric else "assumed")
            if review and cell in hidden_exceptions:
                result["review"]["selected_hidden"] = cell
            by_cell, targets, cost_checks = hidden_exceptions, hidden_targets, hidden_costs
        else:
            if cell not in keys:
                raise ValueError(f"no registered Mine Stats or AISC line at {cell}")
            if review and any(case["observations"][-1].get("at") == cell for case in bridges):
                result["review"]["selected_rate"] = cell
            item = next((i for i in payload["instances"] if i["at"] == cell), None)
            first = next((a for a, b in reprints if b == cell), cell)
            appearances = [first] + [b for a, b in reprints if a == first]
            result["target"] = dict(keys[cell], at=cell, sha256=claims[cell]["sha256"],
                                    evidence=claims[cell]["evidence"], knowledge=claims[cell]["knowledge"],
                                    value=claims[cell]["value"], family=None, state=None, operands=[],
                                    appearances=[{"at": at, "sha256": claims[at]["sha256"],
                                                  "vintage": keys[at]["vintage"]} for at in appearances])
        if item is None:
            return result
        result["target"].update(family=item["family"], state=item["state"],
                                operands=[{k: op[k] for k in ("at", "role", "sha256", "v", "token") if k in op}
                                          for op in item["cited"]["operands"]])
        if item["state"] == "iv":
            result["target"].update(missing_fact=by_cell[cell]["missing_fact"],
                                    closing_document=by_cell[cell]["closing_document"])
        elif item["state"] == "iii":
            result["target"]["certificate"] = by_cell[cell]["certificate"]
        if item["family"] == "cos_per_oz" and item["state"] in ("i", "iv"):
            # E860. The citations above distinguish the earlier operating adjustment from
            # later sustaining costs. A numeric share on the Claim is not itself a multiplier.
            roles = {role for _, role in targets[cell, item["family"]][1]}
            if "member_rate" in roles:
                rule = "Weight member rates by attributable ounces sold."
            elif "label_check" in roles:
                rule = "Apply the registered share to cost of sales before dividing by ounces sold."
            else:
                rule = "Use cost of sales directly. No nonzero operating adjustment precedes total cash costs."
            result["target"]["cost_of_sales_rule"] = rule
            if registered and cell in cost_checks:
                result["target"]["cost_check"] = cost_checks[cell]
    return result


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, TypeError) as error:
        raise SystemExit(str(error)) from error
