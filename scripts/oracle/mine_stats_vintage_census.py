# FACT: The input is the independent openpyxl read from mine_stats_extract3.py (W1).
# Usage: mine_stats_vintage_census.py PROFILE WORKBOOK_DIR EXTRACT [ASSURANCE] [--site-quarters PATH]
# EXTRACT must come from the same registered Mine Stats workbooks as ASSURANCE.
"""Check Mine Stats Claim values and the first-to-later ledger against the workbooks."""

import argparse
import hashlib
import json
import re
import tomllib
from collections import Counter, defaultdict
from decimal import Decimal, InvalidOperation
from fractions import Fraction
from pathlib import Path

from claim_body_known_answers import blake3, crc32c, s
from formats import Unsupported, parse_format, read_displayed


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise SystemExit(f"{path}: {error}") from error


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


def check_operands(payload, claims, stored, displayed, aisc_files, difference):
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


def check_claims(rows, payload, cells, stored, displayed, aisc_files, statuses=()):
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
                         ensure_ascii=False))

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
                }, ensure_ascii=False))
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
    operands, checked = check_operands(payload, by_locator, stored, displayed, aisc_files, difference)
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
    actual = {r["file"]: (r["kind"], r["quarter"], r["sha256"], r["bytes"]["v"])
              for r in payload["sources"]}
    if len(actual) != len(payload["sources"]) or actual != expected:
        raise ValueError("receipt sources differ from the registered workbook set")
    return {file: (row[2], row[1]) for file, row in expected.items() if row[0] == "aisc_reconciliation"}


def assurance_payload(receipt):
    flags = ("reserve_disclosure_claim", "execution_authorized",
             "geotechnical_signoff", "regulatory_compliance_claim")
    payload = receipt["payload"]
    if (receipt["schema_version"] != "fmine.env.v1" or receipt["verb"] != "assure public"
            or receipt["status"] != "ok" or receipt["refusal"] is not None
            or type(receipt["exit_code"]) is not int or receipt["exit_code"] != 0
            or any(receipt["flags"][flag] is not False for flag in flags)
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
    args = parser.parse_args()
    if not args.assurance and not args.site_quarters:
        parser.error("provide ASSURANCE or --site-quarters")
    profile = tomllib.loads(args.profile.read_text(encoding="utf-8"))
    rows = read_json(args.extract)
    through = max((release(r) for r in rows), default="")
    sources = {}
    displayed = {}
    stored = {}
    kinds = {"mine_stats", "aisc_reconciliation"} if args.assurance else {"mine_stats"}
    for source in profile["source"]:
        quarter = source["quarter"]
        if quarter > through or source["kind"] not in kinds:
            continue
        file = source["file"]
        cells = {}
        raw = {}
        workbook = args.workbook_dir / file
        result = read_displayed(workbook, False, cells, stored=raw)
        if result["sha256"] != source["sha256"] or workbook.stat().st_size != source["bytes"]:
            raise SystemExit(f"unregistered bytes for {workbook}")
        if source["kind"] == "mine_stats":
            sources[file] = source["sha256"], quarter
        displayed.update({f"{file}:{sheet}!{cell}": value for (sheet, cell), value in cells.items()})
        stored.update({f"{file}:{sheet}!{cell}": value for (sheet, cell), value in raw.items()})
    if not sources or {locator(row).split(":", 1)[0] for row in rows} != set(sources):
        raise SystemExit("independent extraction does not cover the registered file set")
    cells, population = independent_cells(rows, profile, sources, stored)
    site_quarters(population, displayed, args.site_quarters, args.assurance is not None)
    if not args.assurance:
        return
    expected = expected_pairs(rows, profile, displayed)
    payload = assurance_payload(read_json(args.assurance))
    ledger = payload["cross_vintage_ledger"]["mine_stats"]
    aisc_files = check_sources(payload, profile, through)
    count = payload["identity_ledger"]["instances"]["v"]
    if type(count) is not int or count != len(payload["instances"]):
        raise ValueError("identity instance count differs from the cited ledger")
    if aisc_files and not count:
        raise ValueError("no cited instances for the registered AISC sources")
    claims = check_claims(rows, payload, cells, stored, displayed, aisc_files, profile["subject_status"])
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
        if ledger[key] != want:
            raise SystemExit(f"{key}: expected {want}, got {ledger[key]}")
    for name, count in sorted(counts.items()):
        print(f"{name}={count}")
    print(f"token_changes={sum(reason == 'token' for _, _, reason, _ in expected.values())}")
    print(f"glyph_changes={sum(glyph for _, _, _, glyph in expected.values())}")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, TypeError) as error:
        raise SystemExit(str(error)) from error
